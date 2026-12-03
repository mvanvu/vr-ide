//! The one place that spawns git for writes (threat model SEC-O1).
//!
//! Same hardening as vr-git's read runner (absolute git, scrubbed environment, fixed config,
//! own session, wall limit with group kill) except for one policy: hooks and filter drivers run
//! as the repo configures them, because a commit that skipped them would differ from the user's.

use std::ffi::{OsStr, OsString};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal};

use crate::{Result, WriteError};

/// Limits and environment of the write runner.
#[derive(Debug, Clone)]
pub struct Options {
    /// Wall-clock limit of one git write (hooks included).
    pub timeout: Duration,
    /// Wall-clock limit of the signing probe run before a commit when `commit.gpgSign` is set.
    pub sign_probe_timeout: Duration,
    /// Byte cap on the captured stdout of one command.
    pub max_output: usize,
    /// Environment git starts from (filtered, see [`child_env`]); `None` = this process's.
    pub env: Option<Vec<(OsString, OsString)>>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(600),
            sign_probe_timeout: Duration::from_secs(10),
            max_output: 16 << 20,
            env: None,
        }
    }
}

/// Variables set for every child, after every outer `GIT_*` is removed.
const FIXED_ENV: &[(&str, &str)] = &[
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_PAGER", "cat"),
    ("PAGER", "cat"),
    ("GIT_EDITOR", "true"),
    ("GIT_SEQUENCE_EDITOR", "true"),
    ("GIT_MERGE_AUTOEDIT", "no"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_LITERAL_PATHSPECS", "1"),
    // Untranslated messages: the few refusals told apart by text (dirty, not a fast-forward,
    // signing) read the same in every locale. Hooks inherit it.
    ("LC_ALL", "C"),
    // pinentry opens this tty by path; /dev/null makes a passphrase prompt fail instead of
    // drawing over the editor.
    ("GPG_TTY", "/dev/null"),
    // ssh-keygen (gpg.format=ssh) never falls back to an askpass window.
    ("SSH_ASKPASS_REQUIRE", "never"),
];

/// Outer variables removed: pinentry terminal hints, and `LANGUAGE`, which gettext would
/// otherwise prefer over `LC_ALL`.
const DROP_ENV: &[&str] = &["GPG_AGENT_INFO", "PINENTRY_USER_DATA", "LANGUAGE"];

/// Config forced on every command. Unlike vr-git, `core.hooksPath` and the filter drivers are
/// left alone (hooks and filters run as configured).
const FIXED_CONFIG: &[(&str, &str)] = &[
    ("core.fsmonitor", "false"),
    ("core.pager", "cat"),
    ("protocol.allow", "never"),
    ("color.ui", "false"),
    ("core.quotePath", "false"),
    ("diff.external", ""),
    ("log.showSignature", "false"),
    ("i18n.logOutputEncoding", "UTF-8"),
];

/// Config added for the plugin source calls only ([`Runner::git_plugin`]): no hooks, no
/// credential helper (the empty value clears the list), no automatic gc or maintenance (a
/// snapshot export reads objects without the fetch lock), no submodules, checked objects.
pub(crate) const PLUGIN_CONFIG: &[(&str, &str)] = &[
    ("core.hooksPath", "/dev/null"),
    ("credential.helper", ""),
    ("core.askPass", ""),
    ("gc.auto", "0"),
    ("maintenance.auto", "false"),
    ("fetch.recurseSubmodules", "false"),
    ("submodule.recurse", "false"),
    ("transfer.fsckObjects", "true"),
    ("fetch.writeCommitGraph", "false"),
];

/// One plugin source spawn ([`Runner::git_plugin`]).
pub(crate) struct PluginCall<'a> {
    pub cwd: &'a Path,
    pub git_dir: Option<&'a Path>,
    /// The one transport allowed for this call: `https`, `file`, or `none` for local reads.
    pub protocol: &'a str,
    pub args: &'a [&'a OsStr],
    pub stdin: Option<&'a [u8]>,
    pub timeout: Duration,
    /// A private index file (`GIT_INDEX_FILE`, absolute) instead of the repository's own.
    pub index: Option<&'a Path>,
    /// Config added after [`PLUGIN_CONFIG`] for this call only: the work clone's commit
    /// identity, and for `push_rules_branch` alone the user's `credential.*` entries.
    pub extra: &'a [(String, String)],
}

const STDERR_CAP: usize = 64 << 10;

/// How long the pipe readers may take after the child exited.
const PIPE_GRACE: Duration = Duration::from_secs(2);

/// Output of one command.
#[derive(Debug)]
pub(crate) struct Output {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

/// The git runner (cheap to clone).
#[derive(Debug, Clone)]
pub(crate) struct Runner {
    exe: PathBuf,
    env: Vec<(OsString, OsString)>,
    pub opts: Options,
}

/// One spawn: working directory, arguments, input and wall limit.
pub(crate) struct Call<'a> {
    pub cwd: &'a Path,
    pub args: &'a [&'a OsStr],
    pub stdin: Option<&'a [u8]>,
    pub timeout: Duration,
}

impl Runner {
    pub fn new(opts: Options) -> Result<Runner> {
        let base: Vec<(OsString, OsString)> = match &opts.env {
            Some(env) => env.clone(),
            None => std::env::vars_os().collect(),
        };
        let exe = find_in_path(&base, "git").ok_or(WriteError::GitNotFound)?;
        let env = child_env(&base);
        Ok(Runner { exe, env, opts })
    }

    /// The (filtered) environment every child gets.
    pub fn env(&self) -> &[(OsString, OsString)] {
        &self.env
    }

    /// Value of one variable of the child environment.
    pub fn var(&self, name: &str) -> Option<&OsStr> {
        self.env
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_os_str())
    }

    /// Run git in `cwd`; a non-zero exit is returned in [`Output::code`].
    pub fn git(&self, cwd: &Path, args: &[&OsStr]) -> Result<Output> {
        self.git_index(cwd, None, args, None)
    }

    /// [`Runner::git`] on the index file `index` (`GIT_INDEX_FILE`, absolute) instead of the
    /// worktree's own, with `stdin` fed to git when given.
    pub fn git_index(
        &self,
        cwd: &Path,
        index: Option<&Path>,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
    ) -> Result<Output> {
        let mut cmd = Command::new(&self.exe);
        // GIT_CONFIG_COUNT has command-line scope: it beats the repo's own config.
        let mut vars: Vec<(OsString, OsString)> = vec![(
            "GIT_CONFIG_COUNT".into(),
            FIXED_CONFIG.len().to_string().into(),
        )];
        for (i, (k, v)) in FIXED_CONFIG.iter().enumerate() {
            vars.push((format!("GIT_CONFIG_KEY_{i}").into(), (*k).into()));
            vars.push((format!("GIT_CONFIG_VALUE_{i}").into(), (*v).into()));
        }
        vars.push(("GIT_ALLOW_PROTOCOL".into(), "none".into()));
        if let Some(index) = index {
            vars.push(("GIT_INDEX_FILE".into(), index.into()));
        }
        cmd.arg("--no-pager").arg("--literal-pathspecs");
        cmd.args(args);
        let name = args
            .first()
            .map(|a| a.to_string_lossy().into_owned())
            .unwrap_or_default();
        let call = Call {
            cwd,
            args,
            stdin,
            timeout: self.opts.timeout,
        };
        self.spawn(cmd, &name, &vars, call)
    }

    /// Run git for the plugin source (P4-1) and nothing else: the user's global and system git
    /// config are not read (`GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`), so no
    /// `insteadOf`, credential helper or proxy rule of theirs applies; [`PLUGIN_CONFIG`] is
    /// forced on top of [`FIXED_CONFIG`]; `GIT_ALLOW_PROTOCOL` is `protocol` (`https` or
    /// `file`) for this call only, while every other call keeps `none`. `git_dir` pins the
    /// repository (no discovery from `cwd`).
    pub fn git_plugin(&self, call: PluginCall<'_>) -> Result<Output> {
        let mut cmd = Command::new(&self.exe);
        let config: Vec<(&str, &str)> = FIXED_CONFIG
            .iter()
            .chain(PLUGIN_CONFIG.iter())
            .copied()
            .chain(call.extra.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .collect();
        let mut vars: Vec<(OsString, OsString)> =
            vec![("GIT_CONFIG_COUNT".into(), config.len().to_string().into())];
        for (i, (k, v)) in config.iter().enumerate() {
            vars.push((format!("GIT_CONFIG_KEY_{i}").into(), (*k).into()));
            vars.push((format!("GIT_CONFIG_VALUE_{i}").into(), (*v).into()));
        }
        vars.push(("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()));
        vars.push(("GIT_CONFIG_NOSYSTEM".into(), "1".into()));
        vars.push(("GIT_ALLOW_PROTOCOL".into(), call.protocol.into()));
        if let Some(dir) = call.git_dir {
            vars.push(("GIT_DIR".into(), dir.into()));
        }
        if let Some(index) = call.index {
            vars.push(("GIT_INDEX_FILE".into(), index.into()));
        }
        cmd.arg("--no-pager").arg("--literal-pathspecs");
        cmd.args(call.args);
        let name = call
            .args
            .first()
            .map(|a| a.to_string_lossy().into_owned())
            .unwrap_or_default();
        let inner = Call {
            cwd: call.cwd,
            args: call.args,
            stdin: call.stdin,
            timeout: call.timeout,
        };
        self.spawn(cmd, &name, &vars, inner)
    }

    /// Run a non-git program (the signing probe) with the same environment and limits.
    /// `program` must be absolute (see [`find_in_path`]).
    pub fn program(&self, program: &Path, call: Call<'_>) -> Result<Output> {
        let mut cmd = Command::new(program);
        cmd.args(call.args);
        let name = program.to_string_lossy().into_owned();
        self.spawn(cmd, &name, &[], call)
    }

    fn spawn(
        &self,
        mut cmd: Command,
        name: &str,
        vars: &[(OsString, OsString)],
        call: Call<'_>,
    ) -> Result<Output> {
        cmd.env_clear()
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .envs(vars.iter().map(|(k, v)| (k, v)))
            .current_dir(call.cwd);
        cmd.stdin(if call.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        // SAFETY: setsid and prctl are async-signal-safe and touch no parent memory. The new
        // session has no controlling terminal, so nothing git starts can open /dev/tty.
        unsafe {
            cmd.pre_exec(|| {
                rustix::process::setsid().map_err(std::io::Error::from)?;
                rustix::process::set_parent_process_death_signal(Some(Signal::KILL))
                    .map_err(std::io::Error::from)?;
                Ok(())
            });
        }
        let mut child = cmd.spawn().map_err(|e| WriteError::Io(e.to_string()))?;
        let group = Pid::from_child(&child);
        let deadline = Instant::now() + call.timeout;

        if let (Some(data), Some(mut pipe)) = (call.stdin, child.stdin.take()) {
            let data = data.to_vec();
            // Detached: a child that never reads its input must not hold the call.
            std::thread::spawn(move || {
                let _ = pipe.write_all(&data);
            });
        }
        // Hooks write to git's stderr, and a helper a hook leaves running in its own session
        // can keep a pipe open after git exits. The readers fill shared buffers and are never
        // joined: once git has exited they get a short grace, then the call returns with what
        // they have.
        let out = Pipe::read(
            child.stdout.take().expect("piped stdout"),
            self.opts.max_output,
        );
        let err = Pipe::read(child.stderr.take().expect("piped stderr"), STDERR_CAP);
        let (status_tx, status_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = status_tx.send(child.wait());
        });

        let left = deadline.saturating_duration_since(Instant::now());
        let status = match status_rx.recv_timeout(left) {
            Ok(status) => status.map_err(|e| WriteError::Io(e.to_string()))?,
            Err(_) => {
                // The child leads its own group: this kills it, its hooks and their children.
                kill_group(group);
                let _ = status_rx.recv_timeout(PIPE_GRACE);
                return Err(WriteError::Timeout(name.to_string()));
            }
        };
        // Background work a hook started on purpose (`ctags &`) is left alone, as in a commit
        // made in a terminal; only a timeout kills the group.
        let grace_end = Instant::now() + PIPE_GRACE;
        let stdout = out.take(grace_end);
        let stderr = err.take(grace_end);
        if out.overflow.load(Ordering::SeqCst) {
            return Err(WriteError::Io(format!(
                "{name}: output over {} bytes",
                self.opts.max_output
            )));
        }
        Ok(Output {
            code: status.code().unwrap_or(-1),
            stdout,
            stderr: String::from_utf8_lossy(&stderr).trim_end().to_string(),
        })
    }
}

/// One output pipe drained by its own thread into a capped buffer.
struct Pipe {
    buf: Arc<Mutex<Vec<u8>>>,
    overflow: Arc<AtomicBool>,
    done: mpsc::Receiver<()>,
}

impl Pipe {
    fn read(mut pipe: impl Read + Send + 'static, cap: usize) -> Pipe {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let overflow = Arc::new(AtomicBool::new(false));
        let (tx, done) = mpsc::channel();
        let (b, o) = (Arc::clone(&buf), Arc::clone(&overflow));
        std::thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        // Keep draining past the cap so the writer never blocks on a full pipe.
                        let mut kept = b.lock().unwrap();
                        let room = cap.saturating_sub(kept.len());
                        if n > room {
                            o.store(true, Ordering::SeqCst);
                        }
                        kept.extend_from_slice(&chunk[..n.min(room)]);
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            let _ = tx.send(());
        });
        Pipe {
            buf,
            overflow,
            done,
        }
    }

    /// What was read by `until`, or by end of file if that comes sooner.
    fn take(&self, until: Instant) -> Vec<u8> {
        let _ = self
            .done
            .recv_timeout(until.saturating_duration_since(Instant::now()));
        std::mem::take(&mut *self.buf.lock().unwrap())
    }
}

fn kill_group(group: Pid) {
    let _ = rustix::process::kill_process_group(group, Signal::KILL);
}

/// Find `name` in `PATH`, skipping empty and relative entries so a binary inside the repo (the
/// child's cwd) is never picked.
pub(crate) fn find_in_path(env: &[(OsString, OsString)], name: &str) -> Option<PathBuf> {
    let path = env
        .iter()
        .find(|(k, _)| k == "PATH")
        .map(|(_, v)| v.clone())?;
    path.as_bytes()
        .split(|&b| b == b':')
        .map(|d| PathBuf::from(OsStr::from_bytes(d)))
        .filter(|d| d.is_absolute())
        .map(|d| d.join(name))
        .find(|f| {
            f.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// The child environment: outer variables minus every `GIT_*` (the repo, index, config and
/// identity come from the cwd and git config only), minus [`DROP_ENV`], plus [`FIXED_ENV`].
pub(crate) fn child_env(base: &[(OsString, OsString)]) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = base
        .iter()
        .filter(|(k, _)| !k.as_bytes().starts_with(b"GIT_"))
        .filter(|(k, _)| !FIXED_ENV.iter().any(|(f, _)| f.as_bytes() == k.as_bytes()))
        .filter(|(k, _)| !DROP_ENV.iter().any(|h| h.as_bytes() == k.as_bytes()))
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
    fn child_env_drops_every_outer_git_var() {
        let out = child_env(&env(&[
            ("PATH", "/usr/bin"),
            ("GIT_DIR", "/x"),
            ("GIT_WORK_TREE", "/x"),
            ("GIT_INDEX_FILE", "/x"),
            ("GIT_CONFIG_PARAMETERS", "'core.hooksPath'='/x'"),
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_AUTHOR_NAME", "Outer"),
            ("GIT_COMMITTER_EMAIL", "outer@x"),
            ("GIT_TERMINAL_PROMPT", "1"),
            ("GPG_TTY", "/dev/pts/3"),
            ("PINENTRY_USER_DATA", "USE_CURSES=1"),
            ("LC_ALL", "vi_VN.UTF-8"),
            ("LANGUAGE", "vi"),
        ]));
        let get = |k: &str| {
            out.iter()
                .filter(|(n, _)| n == k)
                .map(|(_, v)| v.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        for gone in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_CONFIG_PARAMETERS",
            "GIT_CONFIG_COUNT",
            "GIT_AUTHOR_NAME",
            "GIT_COMMITTER_EMAIL",
            "PINENTRY_USER_DATA",
            "LANGUAGE",
        ] {
            assert!(get(gone).is_empty(), "{gone} must be removed");
        }
        assert_eq!(get("GIT_TERMINAL_PROMPT"), vec!["0"]);
        assert_eq!(get("GPG_TTY"), vec!["/dev/null"]);
        assert_eq!(get("GIT_LITERAL_PATHSPECS"), vec!["1"]);
        assert_eq!(get("LC_ALL"), vec!["C"]);
        assert_eq!(get("PATH"), vec!["/usr/bin"]);
    }

    #[test]
    fn fixed_config_keeps_fsmonitor_and_protocol_off_but_not_hooks() {
        let has = |k: &str, v: &str| FIXED_CONFIG.iter().any(|&(a, b)| a == k && b == v);
        assert!(has("core.fsmonitor", "false"));
        assert!(has("protocol.allow", "never"));
        assert!(!FIXED_CONFIG.iter().any(|(k, _)| *k == "core.hooksPath"));
        assert!(!FIXED_CONFIG.iter().any(|(k, _)| k.starts_with("filter.")));
    }

    #[test]
    fn plugin_config_clears_helpers_and_hooks_and_keeps_protocol_never_elsewhere() {
        let has = |k: &str, v: &str| PLUGIN_CONFIG.iter().any(|&(a, b)| a == k && b == v);
        assert!(has("credential.helper", ""));
        assert!(has("core.hooksPath", "/dev/null"));
        assert!(has("gc.auto", "0"));
        assert!(!PLUGIN_CONFIG.iter().any(|(k, _)| k.starts_with("protocol")));
        assert!(FIXED_CONFIG.contains(&("protocol.allow", "never")));
    }

    #[test]
    fn find_in_path_skips_relative_entries() {
        let found = find_in_path(&env(&[("PATH", ".::rel:/usr/bin:/bin")]), "git");
        assert!(found.expect("system git").is_absolute());
    }
}
