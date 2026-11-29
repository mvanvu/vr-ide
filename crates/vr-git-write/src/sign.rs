//! Signing pre-check: when `commit.gpgSign` is on, prove that signing works without a prompt
//! before any commit or merge starts, so a locked key fails fast with one message instead of a
//! pinentry window or a hang.
//!
//! Residual window (accepted): the agent's passphrase cache can expire between the probe and
//! the commit; a graphical pinentry may then open until the write timeout.

use std::ffi::OsStr;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::cmd::{Call, Runner, find_in_path};
use crate::{Result, WriteError};

const PROBE_DATA: &[u8] = b"vr-ide signing probe\n";

fn config(runner: &Runner, cwd: &Path, args: &[&str]) -> Result<Option<String>> {
    let mut argv: Vec<&OsStr> = vec![OsStr::new("config")];
    argv.extend(args.iter().map(OsStr::new));
    let out = runner.git(cwd, &argv)?;
    match out.code {
        0 => Ok(Some(
            String::from_utf8_lossy(&out.stdout).trim().to_string(),
        )),
        1 => Ok(None),
        code => Err(WriteError::Failed {
            cmd: "config".into(),
            code,
            stderr: out.stderr,
        }),
    }
}

/// Whether commits made in `cwd` are signed.
pub(crate) fn enabled(runner: &Runner, cwd: &Path) -> Result<bool> {
    Ok(
        config(runner, cwd, &["--type=bool", "--get", "commit.gpgsign"])?.as_deref()
            == Some("true"),
    )
}

/// The signing key text: a file path (with `~/` expanded from HOME, as git does) or a literal
/// public key.
enum Key {
    File(PathBuf),
    Literal(String),
}

fn ssh_key(runner: &Runner, raw: &str) -> Key {
    if let Some(lit) = raw.strip_prefix("key::") {
        return Key::Literal(lit.to_string());
    }
    if raw.starts_with("ssh-") {
        return Key::Literal(raw.to_string());
    }
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = runner.var("HOME")
    {
        return Key::File(Path::new(home).join(rest));
    }
    Key::File(PathBuf::from(raw))
}

/// A bare program name is looked up in PATH with the runner's rule (absolute entries only);
/// an absolute path is used as is; anything else is refused.
fn resolve_program(runner: &Runner, program: &str) -> Result<PathBuf> {
    if Path::new(program).is_absolute() {
        return Ok(PathBuf::from(program));
    }
    if program.is_empty() || program.contains('/') {
        return Err(WriteError::Signing(format!(
            "signing program {program:?} must be a bare name or an absolute path"
        )));
    }
    find_in_path(runner.env(), program).ok_or_else(|| {
        WriteError::Signing(format!("signing program {program:?} was not found in PATH"))
    })
}

/// Fail with [`WriteError::Signing`] when signing cannot run unattended. Call only when
/// [`enabled`] said yes.
pub(crate) fn probe(runner: &Runner, cwd: &Path) -> Result<()> {
    let format = config(runner, cwd, &["--get", "gpg.format"])?.unwrap_or_else(|| "openpgp".into());
    let program_key = format!("gpg.{format}.program");
    let mut program = config(runner, cwd, &["--get", &program_key])?;
    if program.is_none() && format == "openpgp" {
        program = config(runner, cwd, &["--get", "gpg.program"])?;
    }
    let key = config(runner, cwd, &["--get", "user.signingkey"])?.filter(|k| !k.is_empty());
    // Holds a literal ssh key for the probe; removed on drop.
    let mut key_file: Option<tempfile::NamedTempFile> = None;
    let args: Vec<std::ffi::OsString> = match format.as_str() {
        "openpgp" | "x509" => {
            let key = match key {
                Some(k) => k,
                None => committer_ident(runner, cwd)?,
            };
            // --pinentry-mode error: a key that needs a passphrase not cached in the agent
            // fails at once instead of asking.
            [
                "--status-fd=2",
                "--batch",
                "--no-tty",
                "--pinentry-mode",
                "error",
                "-bsau",
                &key,
            ]
            .map(Into::into)
            .to_vec()
        }
        "ssh" => {
            // No key: git asks gpg.ssh.defaultKeyCommand; that path is left to the commit's
            // own wall limit.
            let Some(raw) = key else { return Ok(()) };
            let path = match ssh_key(runner, &raw) {
                Key::File(p) => p,
                Key::Literal(lit) => {
                    // Agent keys can still prompt (ssh-add -c, 1Password approval), so they
                    // are probed too: -U signs with the agent's copy of this public key.
                    let mut f = tempfile::Builder::new()
                        .prefix("vr-git-write-key-")
                        .tempfile()
                        .map_err(|e| WriteError::Io(format!("key file: {e}")))?;
                    writeln!(f, "{lit}").map_err(|e| WriteError::Io(format!("key file: {e}")))?;
                    let p = f.path().to_path_buf();
                    key_file = Some(f);
                    p
                }
            };
            let mut a: Vec<std::ffi::OsString> =
                ["-Y", "sign", "-n", "git"].map(Into::into).to_vec();
            if key_file.is_some() {
                a.push("-U".into());
            }
            a.push("-f".into());
            a.push(path.into_os_string());
            a
        }
        other => {
            return Err(WriteError::Signing(format!("unknown gpg.format {other:?}")));
        }
    };
    let program = program.unwrap_or_else(|| {
        match format.as_str() {
            "x509" => "gpgsm",
            "ssh" => "ssh-keygen",
            _ => "gpg",
        }
        .to_string()
    });
    let program = resolve_program(runner, &program)?;
    let argv: Vec<&OsStr> = args.iter().map(|a| a.as_os_str()).collect();
    let res = runner.program(
        &program,
        Call {
            cwd,
            args: &argv,
            stdin: Some(PROBE_DATA),
            timeout: runner.opts.sign_probe_timeout,
        },
    );
    drop(key_file);
    let why = match res {
        Ok(out) if out.code == 0 => return Ok(()),
        Ok(out) => last_line(&out.stderr).unwrap_or_else(|| format!("exit {}", out.code)),
        Err(WriteError::Timeout(_)) => "the signer did not finish in time".into(),
        Err(e) => e.to_string(),
    };
    Err(WriteError::Signing(why))
}

fn committer_ident(runner: &Runner, cwd: &Path) -> Result<String> {
    let out = runner.git(cwd, &[OsStr::new("var"), OsStr::new("GIT_COMMITTER_IDENT")])?;
    let ident = out.stdout.as_slice();
    match ident.iter().rposition(|&b| b == b'>') {
        Some(end) if out.code == 0 => {
            Ok(OsStr::from_bytes(&ident[..=end]).to_string_lossy().into_owned())
        }
        _ => Err(WriteError::Signing(
            "no committer identity to pick a signing key; set user.name, user.email or user.signingkey"
                .into(),
        )),
    }
}

fn last_line(s: &str) -> Option<String> {
    s.lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("[GNUPG:]"))
        .map(|l| l.chars().take(300).collect())
}

/// A commit that failed while signing is on, read as a signing failure (messages are in the
/// C locale, see `cmd::FIXED_ENV`).
pub(crate) fn is_sign_failure(stderr: &str) -> bool {
    stderr.contains("failed to sign") || stderr.contains("failed to write commit object")
}
