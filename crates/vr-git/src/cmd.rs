//! The one place that spawns git (threat model SEC-1, SEC-2, SEC-3, SEC-7, SEC-8).

use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use rustix::process::Pid;

use crate::exec::{GitExec, PathProbe, canonicalize_local, probe_local};
use crate::read_commands::check_os_args;
use crate::{GitError, Result};

/// Limits and environment of the git runner.
#[derive(Clone)]
pub struct Options {
    /// Wall-clock limit of an automatic read (gutter, inline blame, branch).
    pub timeout: Duration,
    /// Wall-clock limit of a read the user asked for (the file blame column).
    pub user_timeout: Duration,
    /// Byte cap on the captured output of one command.
    pub max_output: usize,
    /// Byte cap on file contents read for the gutter and inline blame.
    pub max_file: usize,
    /// At most this many git processes run at once for one repo.
    pub max_concurrent: usize,
    /// Environment git starts from (filtered, see [`child_env`]); `None` = this process's.
    pub env: Option<Vec<(OsString, OsString)>>,
    /// Where git runs and paths are probed; `None` = a [`LocalRunner`] built from these
    /// options (today's behaviour). One exec per [`crate::Repo`]: [`crate::Repo::shutdown`] (and
    /// dropping its [`crate::GitWorker`]) calls [`GitExec::shutdown`] on it.
    pub exec: Option<Arc<dyn GitExec>>,
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("timeout", &self.timeout)
            .field("user_timeout", &self.user_timeout)
            .field("max_output", &self.max_output)
            .field("max_file", &self.max_file)
            .field("max_concurrent", &self.max_concurrent)
            .field("env", &self.env.as_ref().map(Vec::len))
            .field("exec", &self.exec.is_some())
            .finish()
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(10),
            user_timeout: Duration::from_secs(30),
            max_output: 64 << 20,
            max_file: 8 << 20,
            max_concurrent: 2,
            env: None,
            exec: None,
        }
    }
}

/// Outer `GIT_*` variables that may reach git; every other one would redirect the repo, index
/// or config (`GIT_DIR`, `GIT_INDEX_FILE`, `GIT_CONFIG_PARAMETERS`, ...) or run programs.
const GIT_ENV_ALLOW: &[&str] = &[
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_AUTHOR_DATE",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
    "GIT_COMMITTER_DATE",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_NOSYSTEM",
    "GIT_CEILING_DIRECTORIES",
];

/// Variables set for every git child, after the outer ones are filtered.
const FIXED_ENV: &[(&str, &str)] = &[
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_PAGER", "cat"),
    ("PAGER", "cat"),
    ("GIT_EDITOR", "true"),
    ("GIT_SEQUENCE_EDITOR", "true"),
    ("GIT_MERGE_AUTOEDIT", "no"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_LITERAL_PATHSPECS", "1"),
    // gpg-agent hands this tty to pinentry, which opens it by path (no controlling terminal
    // needed) and would draw over the TUI and read its keys if any git command asked for a
    // passphrase (SEC-12).
    ("GPG_TTY", "/dev/null"),
];

/// Outer variables that only steer a pinentry to a terminal (`GPG_AGENT_INFO` is read by gpg
/// before 2.1, `PINENTRY_USER_DATA` picks curses mode in common pinentry wrappers).
const TTY_HINT_ENV: &[&str] = &["GPG_AGENT_INFO", "PINENTRY_USER_DATA"];

/// Config forced on every command: nothing config-driven runs (SEC-3) and output keeps the
/// machine shape the parsers expect whatever the user's config says (SEC-4).
pub const FIXED_CONFIG: &[(&str, &str)] = &[
    ("core.fsmonitor", "false"),
    ("core.hooksPath", "/dev/null"),
    ("core.pager", "cat"),
    ("log.showSignature", "false"),
    ("diff.external", ""),
    ("protocol.allow", "never"),
    ("color.ui", "false"),
    ("core.quotePath", "false"),
    // Defence in depth: a submodule's dirty check runs `git status` inside it with the
    // submodule's own config, whose filter drivers are not blanked. No remaining read reaches
    // that, but a future one that diffs the work tree would.
    ("diff.ignoreSubmodules", "dirty"),
    ("diff.noprefix", "false"),
    ("diff.mnemonicPrefix", "false"),
    ("diff.relative", "false"),
    ("diff.renames", "true"),
    ("diff.suppressBlankEmpty", "false"),
    ("diff.interHunkContext", "0"),
    ("diff.submodule", "short"),
    ("status.relativePaths", "false"),
    ("status.renames", "true"),
    ("status.submoduleSummary", "false"),
    ("i18n.logOutputEncoding", "UTF-8"),
    ("blame.ignoreRevsFile", ""),
    ("log.follow", "false"),
    // Defence in depth: keeps a root commit's name-status in any history read that lists files.
    ("log.showRoot", "true"),
];

/// Drivers (`filter.<d>.*`, `diff.<d>.*`) whose program keys are blanked on every command, and
/// `blame.ignoreRevsFile` (see [`IGNORE_REVS_KEY`]).
const DRIVER_KEYS: &str =
    r"^((filter|diff)\..+\.(clean|smudge|process|textconv|command)|blame\.ignorerevsfile)$";

/// `blame.ignoreRevsFile` names a file git reads (and echoes a line of in an error), so a
/// hostile repo could point it at any file the user can read. The forced empty value does not
/// undo it: git keeps the values in a sorted list and applies the empty "reset" before the path.
/// Every `blame` therefore gets `--no-ignore-revs-file`, which clears the list, on any git that
/// has the option (2.23, the first git that reads the key at all); it never depends on the
/// cached driver probe, which does not track included config files. Older git rejects the
/// option and does not read the key, so it is left out there.
const IGNORE_REVS_KEY: &[u8] = b"blame.ignorerevsfile";
const NO_IGNORE_REVS: &str = "--no-ignore-revs-file";

const STDERR_CAP: usize = 64 << 10;

/// Output of one git command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

/// How long and how much one call may take.
#[derive(Debug, Clone)]
pub struct Limits {
    pub timeout: Duration,
    pub max_output: usize,
    /// Once set, the running git is killed (with its group) and the call ends with
    /// [`GitError::Superseded`]: the file blame lane drops a read nobody waits for.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Limits {
    pub fn new(timeout: Duration, max_output: usize) -> Limits {
        Limits {
            timeout,
            max_output,
            cancel: None,
        }
    }
}

#[derive(Default)]
struct Slots {
    busy: Mutex<usize>,
    freed: Condvar,
}

/// Config files whose change means the driver list must be read again.
type ConfigStamp = Vec<Option<(SystemTime, u64)>>;

#[derive(Default)]
struct Live {
    closed: bool,
    groups: Vec<Pid>,
}

struct Drivers {
    stamp: ConfigStamp,
    forced: Forced,
}

/// What the driver-list read found: the extra config to force.
#[derive(Clone, Default)]
struct Forced {
    config: Vec<(OsString, OsString)>,
}

struct Inner {
    exe: PathBuf,
    env: Vec<(OsString, OsString)>,
    opts: Options,
    slots: Slots,
    /// Process groups of the running gits, killed by [`LocalRunner::shutdown`].
    live: Mutex<Live>,
    drivers: Mutex<Option<Drivers>>,
    /// Whether this git has `blame --no-ignore-revs-file` (read once, from `git --version`).
    has_no_ignore_revs: OnceLock<bool>,
    /// Config files watched for driver changes (filled once the repo is known).
    config_files: Mutex<Vec<PathBuf>>,
}

/// The hardened local git runner (cheap to clone): every vr-git read on this machine goes
/// through it, and the remote helper runs forwarded reads through the same code (SEC-R22).
#[derive(Clone)]
pub struct LocalRunner {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for LocalRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalRunner")
            .field("exe", &self.inner.exe)
            .finish()
    }
}

impl LocalRunner {
    /// Find `git` (absolute `PATH` entries only) in `opts.env` (or this process's environment)
    /// and keep the filtered child environment. `opts.exec` is ignored: this is the runner.
    pub fn new(opts: Options) -> Result<LocalRunner> {
        let base: Vec<(OsString, OsString)> = match &opts.env {
            Some(env) => env.clone(),
            None => std::env::vars_os().collect(),
        };
        let exe = find_git(&base).ok_or(GitError::GitNotFound)?;
        let env = child_env(&base);
        Ok(LocalRunner {
            inner: Arc::new(Inner {
                exe,
                env,
                opts: Options { exec: None, ..opts },
                slots: Slots::default(),
                live: Mutex::new(Live::default()),
                drivers: Mutex::new(None),
                config_files: Mutex::new(Vec::new()),
                has_no_ignore_revs: OnceLock::new(),
            }),
        })
    }

    pub fn options(&self) -> &Options {
        &self.inner.opts
    }

    /// Remember which config files may define drivers, once the repo's git dirs are known, so
    /// the driver list is read again only when one of them changes. Without it the list is
    /// read before every command (safe, one extra `git config` per call).
    pub fn watch_config(&self, git_dir: &Path, common_dir: &Path) {
        let mut files = vec![common_dir.join("config"), git_dir.join("config.worktree")];
        let get = |k: &str| {
            self.inner
                .env
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| PathBuf::from(v))
        };
        if let Some(global) = get("GIT_CONFIG_GLOBAL") {
            files.push(global);
        }
        if let Some(home) = get("HOME") {
            files.push(home.join(".gitconfig"));
            files.push(home.join(".config/git/config"));
        }
        if let Some(xdg) = get("XDG_CONFIG_HOME") {
            files.push(xdg.join("git/config"));
        }
        files.push(PathBuf::from("/etc/gitconfig"));
        *self.inner.config_files.lock().unwrap() = files;
        *self.inner.drivers.lock().unwrap() = None;
    }

    /// Blank the program keys of every configured filter/diff driver. An empty
    /// `filter.<d>.process` / `clean` / `smudge` makes git skip the driver, and `required=false`
    /// keeps a required one from failing the read (proved by the hostile-config tests). The read
    /// runs under the caller's limits (its timeout, at most the runner's, and its cancel flag),
    /// so a hung git cannot hold a call longer than the caller asked for.
    fn driver_config(&self, cwd: &Path, call: &Limits) -> Result<Forced> {
        let stamp = self.config_stamp();
        if let Some(d) = self.inner.drivers.lock().unwrap().as_ref()
            && !stamp.is_empty()
            && d.stamp == stamp
        {
            return Ok(d.forced.clone());
        }
        let args: [&OsStr; 4] = [
            "config".as_ref(),
            "--null".as_ref(),
            "--get-regexp".as_ref(),
            DRIVER_KEYS.as_ref(),
        ];
        let lim = Limits {
            cancel: call.cancel.clone(),
            ..Limits::new(
                self.inner.opts.timeout.min(call.timeout),
                self.inner.opts.max_output,
            )
        };
        let out = self.spawn(cwd, &args, None, lim, &[])?;
        // Exit 1 = no such key; anything else unexpected is an error rather than an unprotected run.
        if out.code != 0 && out.code != 1 {
            return Err(GitError::Failed {
                cmd: "config".into(),
                code: out.code,
                stderr: out.stderr,
            });
        }
        let mut config = Vec::new();
        let mut seen: Vec<Vec<u8>> = Vec::new();
        for rec in out.stdout.split(|&b| b == 0).filter(|r| !r.is_empty()) {
            let key = rec.split(|&b| b == b'\n').next().unwrap_or_default();
            if key.eq_ignore_ascii_case(IGNORE_REVS_KEY) {
                // Cleared on every blame by [`NO_IGNORE_REVS`], not by the probe.
                continue;
            }
            let Some(first) = key.iter().position(|&b| b == b'.') else {
                continue;
            };
            let Some(last) = key.iter().rposition(|&b| b == b'.') else {
                continue;
            };
            if last <= first {
                continue;
            }
            let section_and_name = key[..last].to_vec();
            if seen.contains(&section_and_name) {
                continue;
            }
            let blank: &[&str] = if key.starts_with(b"filter.") {
                &["clean", "smudge", "process"]
            } else {
                &["textconv", "command"]
            };
            for k in blank {
                config.push((join_key(&section_and_name, k), OsString::new()));
            }
            if key.starts_with(b"filter.") {
                config.push((
                    join_key(&section_and_name, "required"),
                    OsString::from("false"),
                ));
            }
            seen.push(section_and_name);
        }
        let forced = Forced { config };
        *self.inner.drivers.lock().unwrap() = Some(Drivers {
            stamp,
            forced: forced.clone(),
        });
        Ok(forced)
    }

    /// Whether this git knows `blame --no-ignore-revs-file` (2.23+), read once. An unreadable
    /// version counts as supported: a blame that fails is safer than one that reads the file.
    fn supports_no_ignore_revs(&self, cwd: &Path, call: &Limits) -> bool {
        if let Some(v) = self.inner.has_no_ignore_revs.get() {
            return *v;
        }
        let lim = Limits {
            cancel: call.cancel.clone(),
            ..Limits::new(
                self.inner.opts.timeout.min(call.timeout),
                self.inner.opts.max_output,
            )
        };
        let args: [&OsStr; 1] = ["--version".as_ref()];
        let Ok(out) = self.spawn(cwd, &args, None, lim, &[]) else {
            return true;
        };
        let text = String::from_utf8_lossy(&out.stdout);
        let mut nums = text
            .trim()
            .strip_prefix("git version ")
            .unwrap_or_default()
            .split('.')
            .map(|p| {
                p.chars()
                    .take_while(char::is_ascii_digit)
                    .collect::<String>()
            })
            .map(|p| p.parse::<u32>().ok());
        let ok = match (nums.next().flatten(), nums.next().flatten()) {
            (Some(major), Some(minor)) => (major, minor) >= (2, 23),
            _ => true,
        };
        *self.inner.has_no_ignore_revs.get_or_init(|| ok)
    }

    fn config_stamp(&self) -> ConfigStamp {
        let files = self.inner.config_files.lock().unwrap();
        files
            .iter()
            .map(|f| {
                std::fs::metadata(f)
                    .ok()
                    .map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()))
            })
            .collect()
    }

    fn spawn(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
        lim: Limits,
        drivers: &[(OsString, OsString)],
    ) -> Result<Output> {
        // The one local spawn: a remote window's path never becomes a local git's cwd (SEC-R8).
        vr_core::fence::check(cwd)?;
        let _slot = self.acquire();
        if cancelled(&lim) {
            return Err(GitError::Superseded);
        }
        if self.inner.live.lock().unwrap().closed {
            return Err(GitError::ShutDown);
        }
        let mut cmd = Command::new(&self.inner.exe);
        cmd.current_dir(cwd)
            .env_clear()
            .envs(self.inner.env.iter().map(|(k, v)| (k, v)));
        let config: Vec<(OsString, OsString)> = FIXED_CONFIG
            .iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v)))
            .chain(drivers.iter().cloned())
            .collect();
        // GIT_CONFIG_COUNT carries keys verbatim, so driver names with '=' or spaces stay safe
        // (a `-c` argument would split at the first '=').
        cmd.env("GIT_CONFIG_COUNT", config.len().to_string());
        for (i, (k, v)) in config.iter().enumerate() {
            cmd.env(format!("GIT_CONFIG_KEY_{i}"), k)
                .env(format!("GIT_CONFIG_VALUE_{i}"), v);
        }
        // Beats every protocol.* config key; "none" names no transport.
        cmd.env("GIT_ALLOW_PROTOCOL", "none");
        cmd.arg("--no-pager");
        cmd.arg("--literal-pathspecs");
        cmd.args(args);
        cmd.stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        // SAFETY: setsid is async-signal-safe and touches no memory of the parent.
        unsafe {
            cmd.pre_exec(|| {
                rustix::process::setsid()
                    .map(|_| ())
                    .map_err(std::io::Error::from)
            });
        }
        let name = cmd_name(args);
        let mut child = cmd.spawn()?;
        let group = Pid::from_child(&child);
        {
            // Registered under the same lock shutdown() takes, so no git escapes it.
            let mut live = self.inner.live.lock().unwrap();
            if live.closed {
                drop(live);
                kill_group(group);
                let _ = child.wait();
                return Err(GitError::ShutDown);
            }
            live.groups.push(group);
        }

        let writer = match (stdin, child.stdin.take()) {
            (Some(data), Some(mut pipe)) => {
                let data = data.to_vec();
                Some(std::thread::spawn(move || {
                    let _ = pipe.write_all(&data);
                }))
            }
            _ => None,
        };
        let started = Instant::now();
        let mut err_pipe = child.stderr.take().expect("piped stderr");
        let err_reader = std::thread::spawn(move || {
            let mut kept = Vec::new();
            let mut buf = [0u8; 8192];
            loop {
                match err_pipe.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let room = STDERR_CAP.saturating_sub(kept.len());
                        kept.extend_from_slice(&buf[..n.min(room)]);
                    }
                }
            }
            kept
        });
        let mut out_pipe = child.stdout.take().expect("piped stdout");
        let (tx, rx) = mpsc::channel();
        let cap = lim.max_output;
        let out_reader = std::thread::spawn(move || {
            let mut out = Vec::new();
            let mut buf = [0u8; 8192];
            let res = loop {
                match out_pipe.read(&mut buf) {
                    Ok(0) => break Ok(out),
                    Ok(n) => {
                        if out.len() + n > cap {
                            break Err(None);
                        }
                        out.extend_from_slice(&buf[..n]);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => break Err(Some(e.to_string())),
                }
            };
            let _ = tx.send(res);
        });

        let tick = Duration::from_millis(50);
        let stdout = loop {
            let elapsed = started.elapsed();
            if elapsed >= lim.timeout {
                break Err(GitError::Timeout(name.clone()));
            }
            if cancelled(&lim) {
                break Err(GitError::Superseded);
            }
            match rx.recv_timeout(tick.min(lim.timeout - elapsed)) {
                Ok(Ok(out)) => break Ok(out),
                Ok(Err(None)) => {
                    break Err(GitError::TooLarge {
                        cmd: name.clone(),
                        limit: cap,
                    });
                }
                Ok(Err(Some(e))) => break Err(GitError::Io(e)),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break Err(GitError::Io("output reader stopped".into()));
                }
            }
        };
        if stdout.is_err() {
            kill_group(group);
        }
        let status = child.wait();
        let shut_down = {
            let mut live = self.inner.live.lock().unwrap();
            live.groups.retain(|&g| g != group);
            live.closed
        };
        // Anything git left in its session (a hung helper) goes with it.
        kill_group(group);
        let status = status?;
        let _ = out_reader.join();
        let stderr = err_reader.join().unwrap_or_default();
        if let Some(w) = writer {
            let _ = w.join();
        }
        if shut_down {
            return Err(GitError::ShutDown);
        }
        let stdout = stdout?;
        Ok(Output {
            code: status.code().unwrap_or(-1),
            stdout,
            stderr: String::from_utf8_lossy(&stderr).trim_end().to_string(),
        })
    }

    fn acquire(&self) -> SlotGuard<'_> {
        let slots = &self.inner.slots;
        let max = self.inner.opts.max_concurrent.max(1);
        let mut busy = slots.busy.lock().unwrap();
        while *busy >= max {
            busy = slots.freed.wait(busy).unwrap();
        }
        *busy += 1;
        SlotGuard(slots)
    }
}

impl GitExec for LocalRunner {
    /// Run git in `cwd`; a non-zero exit is returned in [`Output::code`], not as an error.
    /// `args` must pass [`crate::check_args`] (refused with [`GitError::Refused`]), and `cwd` must pass
    /// the fence (SEC-R8) before anything on disk is read.
    fn run(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
        lim: &Limits,
    ) -> Result<Output> {
        check_os_args(args)?;
        vr_core::fence::check(cwd)?;
        let started = Instant::now();
        // Only reads run, so the driver programs are always blanked.
        let forced = self.driver_config(cwd, lim).map_err(|e| match e {
            GitError::Timeout(_) => GitError::Timeout(cmd_name(args)),
            e => e,
        })?;
        // One deadline for both: the driver-list read used part of the caller's time.
        let left = lim.timeout.saturating_sub(started.elapsed());
        if left.is_zero() {
            return Err(GitError::Timeout(cmd_name(args)));
        }
        let lim = Limits {
            timeout: left,
            ..lim.clone()
        };
        let with_flag: Vec<&OsStr>;
        let args = match args.split_first() {
            Some((&sub, rest))
                if sub == OsStr::new("blame") && self.supports_no_ignore_revs(cwd, &lim) =>
            {
                with_flag = [sub, OsStr::new(NO_IGNORE_REVS)]
                    .into_iter()
                    .chain(rest.iter().copied())
                    .collect();
                &with_flag[..]
            }
            _ => args,
        };
        self.spawn(cwd, args, stdin, lim, &forced.config)
    }

    fn probe(&self, paths: &[&Path]) -> Vec<Option<PathProbe>> {
        paths.iter().map(|p| probe_local(p)).collect()
    }

    fn canonicalize(&self, p: &Path) -> Option<PathBuf> {
        canonicalize_local(p)
    }

    /// Kill every running git of this runner (all clones of the handle) with its process
    /// group, and refuse later runs with [`GitError::ShutDown`].
    fn shutdown(&self) {
        let mut live = self.inner.live.lock().unwrap();
        live.closed = true;
        for &pid in &live.groups {
            kill_group(pid);
        }
    }
}

struct SlotGuard<'a>(&'a Slots);

impl Drop for SlotGuard<'_> {
    fn drop(&mut self) {
        *self.0.busy.lock().unwrap() -= 1;
        self.0.freed.notify_one();
    }
}

fn cancelled(lim: &Limits) -> bool {
    lim.cancel
        .as_ref()
        .is_some_and(|c| c.load(Ordering::SeqCst))
}

fn kill_group(group: Pid) {
    let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
}

fn join_key(section_and_name: &[u8], key: &str) -> OsString {
    let mut v = section_and_name.to_vec();
    v.push(b'.');
    v.extend_from_slice(key.as_bytes());
    OsString::from_vec(v)
}

pub(crate) fn cmd_name(args: &[&OsStr]) -> String {
    args.first()
        .map(|a| a.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Find `git` in `PATH`, skipping empty and relative entries so a `git` inside the opened repo
/// (the child's cwd) can never be picked.
fn find_git(env: &[(OsString, OsString)]) -> Option<PathBuf> {
    let path = env
        .iter()
        .find(|(k, _)| k == "PATH")
        .map(|(_, v)| v.clone())?;
    path.as_bytes()
        .split(|&b| b == b':')
        .map(|d| PathBuf::from(OsStr::from_bytes(d)))
        .filter(|d| d.is_absolute())
        .map(|d| d.join("git"))
        .find(|f| {
            f.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// The child environment: outer variables minus every `GIT_*` not in [`GIT_ENV_ALLOW`], plus
/// [`FIXED_ENV`], minus [`TTY_HINT_ENV`]. The repo is chosen by the child's cwd only.
pub(crate) fn child_env(base: &[(OsString, OsString)]) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = base
        .iter()
        .filter(|(k, _)| {
            let k = k.as_bytes();
            !k.starts_with(b"GIT_") || GIT_ENV_ALLOW.iter().any(|a| a.as_bytes() == k)
        })
        .filter(|(k, _)| !FIXED_ENV.iter().any(|(f, _)| f.as_bytes() == k.as_bytes()))
        .filter(|(k, _)| !TTY_HINT_ENV.iter().any(|h| h.as_bytes() == k.as_bytes()))
        .cloned()
        .collect();
    env.extend(
        FIXED_ENV
            .iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v))),
    );
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v)))
            .collect()
    }

    #[test]
    fn child_env_drops_outer_git_vars_except_the_allowlist() {
        let out = child_env(&env(&[
            ("PATH", "/usr/bin"),
            ("GIT_DIR", "/x"),
            ("GIT_WORK_TREE", "/x"),
            ("GIT_INDEX_FILE", "/x"),
            ("GIT_CONFIG_PARAMETERS", "'core.fsmonitor'='x'"),
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_TRACE", "/tmp/t"),
            ("GIT_EXTERNAL_DIFF", "x"),
            ("GIT_TERMINAL_PROMPT", "1"),
            ("GIT_CONFIG_GLOBAL", "/h/.gitconfig"),
            ("GIT_AUTHOR_NAME", "A"),
        ]));
        let keys: Vec<String> = out
            .iter()
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        for gone in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_CONFIG_PARAMETERS",
            "GIT_TRACE",
            "GIT_EXTERNAL_DIFF",
        ] {
            assert!(!keys.contains(&gone.to_string()), "{gone} must be removed");
        }
        assert!(keys.contains(&"GIT_CONFIG_GLOBAL".to_string()));
        assert!(keys.contains(&"PATH".to_string()));
        let prompt: Vec<_> = out
            .iter()
            .filter(|(k, _)| k == "GIT_TERMINAL_PROMPT")
            .collect();
        assert_eq!(prompt.len(), 1);
        assert_eq!(prompt[0].1, "0");
        assert!(
            out.iter()
                .any(|(k, v)| k == "GIT_OPTIONAL_LOCKS" && v == "0")
        );
    }

    #[test]
    fn find_git_skips_relative_and_empty_path_entries() {
        let dir = tempfile::tempdir().unwrap();
        let rel = dir.path().join("rel");
        std::fs::create_dir(&rel).unwrap();
        let shim = rel.join("git");
        std::fs::write(&shim, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
        let found = find_git(&env(&[("PATH", ".::rel:/usr/bin:/bin")]));
        let found = found.expect("system git");
        assert!(found.is_absolute());
        assert_ne!(found, shim);
    }

    #[test]
    fn child_env_never_passes_the_terminal_to_gpg() {
        let out = child_env(&env(&[
            ("PATH", "/usr/bin"),
            ("GPG_TTY", "/dev/pts/7"),
            ("GPG_AGENT_INFO", "/run/S.gpg-agent:0:1"),
            ("PINENTRY_USER_DATA", "USE_CURSES=1"),
        ]));
        let get = |k: &str| {
            out.iter()
                .filter(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(get("GPG_TTY"), vec![OsString::from("/dev/null")]);
        assert!(get("GPG_AGENT_INFO").is_empty());
        assert!(get("PINENTRY_USER_DATA").is_empty());
    }
}
