//! The headless ssh master of a saved connection (SEC-S2-13, SEC-S2-14, SEC-S2-21, SEC-S2-22).
//!
//! vr-ide starts `ssh -N` itself with its own control socket, answers its prompts through
//! `SSH_ASKPASS` (the only place those variables are set, SEC-S2-12) and then runs every channel
//! through that socket. The master:
//!
//! - needs OpenSSH 8.4 or newer ([`ssh_version`]); from 8.7 it carries
//!   `ForkAfterAuthentication=no`, so a config that forks cannot move it out of reach;
//! - always carries `LogLevel=ERROR`, `VisualHostKey=no`, `FingerprintHash=sha256` and an
//!   explicit `StrictHostKeyChecking` mapped from `ssh -G -N` ([`HostKeyCheck`]): the
//!   changed-key marker goes to ssh's own log, the host key prompt keeps one shape, and no config
//!   block can turn the host key check off;
//! - always carries `-E <socket folder>/log` ([`OwnLines`]): ssh writes its own lines (its
//!   warnings, its refusal, its errors) to that file, apart from the stderr it shares with a
//!   ProxyJump or `ProxyCommand` child, where a jump host's banner lands;
//! - is started from one long-lived thread (`PR_SET_PDEATHSIG` follows the forking thread) as
//!   the leader of a new session: no controlling terminal, stdin `/dev/null`, its own process
//!   group, SIGTERM when vr-ide dies;
//! - ends in a fixed order ([`Master::end`]): `-O exit`, up to 2 s, SIGTERM to its group, 2 s,
//!   SIGKILL, then the socket folder goes; whatever is left in its process group once it exited
//!   (a `ProxyCommand` that ignores SIGHUP) gets SIGKILL;
//! - takes no option before the host but `-p <port>` and `-l <user>`.
//!
//! Its stderr and its own lines are kept only as tails for an explicit Details view and are never
//! logged (SEC-S2-20); [`MasterExit`] is read from the exit code and ssh's own local lines, never
//! from text the server chose.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::Signal;

use super::argv::{self, ASKPASS_ENV, SshEndpoint, forbidden_word};
use super::control::{
    CONTROL_TIMEOUT, ConfigReadError, ControlMaster, UserConfig, parse_config, read_config,
};
use super::process::{self, Proc, RunFail};

/// The oldest OpenSSH the master runs with.
pub const MIN_VERSION: SshVersion = SshVersion { major: 8, minor: 4 };
/// The first OpenSSH that knows `ForkAfterAuthentication`.
pub const FORK_OPTION_FROM: SshVersion = SshVersion { major: 8, minor: 7 };
/// Each step of [`Master::end`] waits this long for the master to go.
pub const END_STEP: Duration = Duration::from_secs(2);
/// How often [`Master::wait_up`] asks the socket.
const UP_POLL: Duration = Duration::from_millis(200);

/// An OpenSSH version, as `ssh -V` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SshVersion {
    pub major: u32,
    pub minor: u32,
}

impl std::fmt::Display for SshVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// The version on the first line of `ssh -V` output (`OpenSSH_9.6p1 Ubuntu-…, OpenSSL …`).
pub fn parse_version(out: &[u8]) -> Option<SshVersion> {
    let text = String::from_utf8_lossy(out);
    let rest = text.lines().next()?.strip_prefix("OpenSSH_")?;
    let (major, rest) = rest.split_once('.')?;
    let minor: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let ok = |s: &str| !s.is_empty() && s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit());
    if !ok(major) || !ok(&minor) {
        return None;
    }
    Some(SshVersion {
        major: major.parse().ok()?,
        minor: minor.parse().ok()?,
    })
}

/// Runs `ssh -V` (it prints to stderr only) and refuses an OpenSSH older than [`MIN_VERSION`]
/// or one whose version cannot be read; gives up at `cancel`.
pub fn ssh_version(ep: &SshEndpoint, cancel: &AtomicBool) -> Result<SshVersion, MasterError> {
    let out = process::run(
        ep.command(&["-V".into()]),
        None,
        CONTROL_TIMEOUT,
        cancel,
        &|_| {},
    )
    .map_err(|f| match f {
        RunFail::Cancelled => MasterError::Cancelled,
        RunFail::Spawn | RunFail::Timeout => MasterError::NoSsh,
    })?;
    let found = (out.code == Some(0))
        .then(|| parse_version(&out.stderr))
        .flatten();
    match found {
        Some(v) if v >= MIN_VERSION => Ok(v),
        v => Err(MasterError::TooOld {
            version: v.map(|v| v.to_string()),
        }),
    }
}

/// The `StrictHostKeyChecking` word the master always carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyCheck {
    /// Unknown keys are refused by ssh (`yes`).
    Yes,
    /// ssh adds unknown keys itself, with no question (`accept-new`).
    AcceptNew,
    /// ssh asks about unknown keys through askpass (`ask`).
    Ask,
}

impl HostKeyCheck {
    /// The `ssh -G` value: `true`/`yes` → `Yes`, `accept-new` → `AcceptNew`, anything else
    /// (`false`, `no`, `off`, `ask`, unknown text) → `Ask`, so the check is never turned off.
    pub fn from_config(v: &str) -> HostKeyCheck {
        match v.to_ascii_lowercase().as_str() {
            "true" | "yes" => HostKeyCheck::Yes,
            "accept-new" => HostKeyCheck::AcceptNew,
            _ => HostKeyCheck::Ask,
        }
    }

    /// The `-o` value.
    pub fn word(self) -> &'static str {
        match self {
            HostKeyCheck::Yes => "StrictHostKeyChecking=yes",
            HostKeyCheck::AcceptNew => "StrictHostKeyChecking=accept-new",
            HostKeyCheck::Ask => "StrictHostKeyChecking=ask",
        }
    }
}

/// What the master's `ssh -G -N` read says, for the master argv and for vr-ide's messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MasterConfig {
    pub host_key: HostKeyCheck,
    /// `userknownhostsfile` as ssh prints it (`/dev/null` when the config keeps no host keys).
    pub known_hosts: Vec<PathBuf>,
    /// `controlpath` and `forwardagent` from the same read, so a connect runs `ssh -G` once.
    pub user: UserConfig,
    /// The login, host and host-key names ssh itself resolved, from the same read; an error
    /// when ssh's output does not state them plainly, so no name is ever guessed.
    pub names: Result<SshNames, SshNamesError>,
}

/// The names ssh uses for the target after applying the user's config (`ssh -G`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshNames {
    /// `user`: the remote login name.
    pub user: String,
    /// `hostname`: the host ssh connects to, in lower case as ssh's prompts and `known_hosts` have
    /// it (`ssh -G` prints an IPv6 address as typed).
    pub hostname: String,
    /// `hostkeyalias`: the name ssh looks the host key up under instead of `hostname`;
    /// `None` when ssh prints no alias or `none`.
    pub host_key_alias: Option<String>,
    /// `port`: 1..=65535.
    pub port: u16,
}

/// Why the `ssh -G` output gave no [`SshNames`]; carries the `ssh -G` key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshNamesError {
    /// The key is not in the output (`user`, `hostname` or `port`).
    Missing(&'static str),
    /// The key has no value, more than one word, is printed twice, (`port`) is not a plain
    /// decimal number in 1..=65535, or (the names) holds a control, BIDI or invisible format
    /// character, a shell metacharacter that OpenSSH refuses in a host name (`hostname` and
    /// `hostkeyalias`), or starts with `-`.
    Malformed(&'static str),
}

/// The ASCII characters ssh itself splits `ssh_config` words on (`\n` ends the line).
const SSH_SPACE: [char; 3] = [' ', '\t', '\r'];

/// The text after the key and exactly one separator on an `ssh -G` line, minus a final `\r`.
/// Nothing else is trimmed: a space or tab around the value stays in it, so [`one_word`]
/// refuses it. The key is not checked here (the caller matched it with `split_whitespace`):
/// a line led by other whitespace, such as `\x0b`, gives the text after its first space or tab
/// and no text when it has none.
fn after_key(line: &str) -> &str {
    let line = line.strip_suffix('\r').unwrap_or(line);
    match line.split_once(SSH_SPACE) {
        Some(("", _)) => " ",
        Some((_, v)) => v,
        None => "",
    }
}

/// `v` when it is one word: not empty and no whitespace of any kind in it.
fn one_word(v: &str) -> Option<&str> {
    (!v.is_empty() && !v.contains(char::is_whitespace)).then_some(v)
}

/// `v` when it is a name safe to show and to quote into a hint: no control character (C0, DEL,
/// C1), no BIDI or invisible format character, no U+FFFD (bytes that were not UTF-8, so not
/// ssh's real name) and no leading `-` (the shape of an option).
fn plain_name(v: &str) -> Option<&str> {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c,
                '\u{061c}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{feff}'
                | '\u{fffd}'
                | '\u{00ad}'
                | '\u{034f}'
                | '\u{180e}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{3164}'
                | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{e0000}'..='\u{e007f}'
                | '\u{e0100}'..='\u{e01ef}')
    };
    (!v.starts_with('-') && !v.chars().any(hidden)).then_some(v)
}

/// `v` when it holds none of the characters OpenSSH refuses in a host name.
fn host_chars(v: &str) -> Option<&str> {
    (!v.contains(|c| "'\"`$\\;&<>|(){}".contains(c))).then_some(v)
}

/// Plain decimal digits only (no sign, no prefix), 1..=65535.
fn port_number(v: &str) -> Option<u16> {
    if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse::<u16>().ok().filter(|p| *p != 0)
}

/// Collects `user`, `hostname`, `hostkeyalias` and `port`; a malformed key wins over a
/// missing one, so the error names the line that is wrong.
#[derive(Default)]
struct NamesReader {
    user: Option<String>,
    hostname: Option<String>,
    alias: Option<Option<String>>,
    port: Option<u16>,
    malformed: Option<&'static str>,
}

impl NamesReader {
    /// `rest` is the line after the key ([`after_key`]).
    fn read(&mut self, key: &'static str, rest: &str) {
        let value = one_word(rest).and_then(|v| match key {
            "port" => Some(v),
            "user" => plain_name(v),
            _ => plain_name(v).and_then(host_chars),
        });
        let seen = match key {
            "user" => self.user.is_some(),
            "hostname" => self.hostname.is_some(),
            "hostkeyalias" => self.alias.is_some(),
            // The remaining key is `port`.
            _ => self.port.is_some(),
        };
        let ok = !seen
            && match (key, value) {
                (_, None) => false,
                ("user", Some(v)) => {
                    self.user = Some(v.to_owned());
                    true
                }
                ("hostname", Some(v)) => {
                    self.hostname = Some(v.to_ascii_lowercase());
                    true
                }
                ("hostkeyalias", Some(v)) => {
                    self.alias = Some((!v.eq_ignore_ascii_case("none")).then(|| v.to_owned()));
                    true
                }
                // `port`
                (_, Some(v)) => port_number(v).map(|p| self.port = Some(p)).is_some(),
            };
        if !ok && self.malformed.is_none() {
            self.malformed = Some(key);
        }
    }

    fn finish(self) -> Result<SshNames, SshNamesError> {
        if let Some(key) = self.malformed {
            return Err(SshNamesError::Malformed(key));
        }
        Ok(SshNames {
            user: self.user.ok_or(SshNamesError::Missing("user"))?,
            hostname: self.hostname.ok_or(SshNamesError::Missing("hostname"))?,
            host_key_alias: self.alias.flatten(),
            port: self.port.ok_or(SshNamesError::Missing("port"))?,
        })
    }
}

/// Reads `stricthostkeychecking`, `userknownhostsfile`, `user`, `hostname`, `hostkeyalias`,
/// `port`, `controlpath` and `forwardagent` from `ssh -G` output.
pub fn parse_master_config(out: &[u8]) -> MasterConfig {
    let text = String::from_utf8_lossy(out);
    let mut host_key = HostKeyCheck::Ask;
    let mut known_hosts = Vec::new();
    let mut names = NamesReader::default();
    for line in text.lines() {
        let mut w = line.split_whitespace();
        match w.next().map(str::to_ascii_lowercase).as_deref() {
            Some("stricthostkeychecking") => {
                host_key = HostKeyCheck::from_config(w.next().unwrap_or_default());
            }
            Some("userknownhostsfile") => known_hosts = w.map(PathBuf::from).collect(),
            Some("user") => names.read("user", after_key(line)),
            Some("hostname") => names.read("hostname", after_key(line)),
            Some("hostkeyalias") => names.read("hostkeyalias", after_key(line)),
            Some("port") => names.read("port", after_key(line)),
            _ => {}
        }
    }
    MasterConfig {
        host_key,
        known_hosts,
        user: parse_config(out),
        names: names.finish(),
    }
}

/// Runs `ssh -G -N <target>` (local only, no connection); gives up at `cancel`.
pub fn master_config(ep: &SshEndpoint, cancel: &AtomicBool) -> Result<MasterConfig, MasterError> {
    match read_config(ep, cancel) {
        Ok(out) => Ok(parse_master_config(&out)),
        Err(ConfigReadError::NoSsh) => Err(MasterError::NoSsh),
        Err(ConfigReadError::Cancelled) => Err(MasterError::Cancelled),
        Err(ConfigReadError::Failed { code, tail }) => Err(MasterError::Config { code, tail }),
    }
}

/// How the master logs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MasterAuth {
    /// Keys and the agent only: password and keyboard-interactive are off.
    Default,
    /// ssh's password prompt, answered through askpass.
    Password,
    /// This key file only (absolute), its passphrase through askpass; password and
    /// keyboard-interactive are off. A relative path is refused with
    /// [`MasterError::BadWord`].
    Key(PathBuf),
}

/// What vr-ide decides for one master.
#[derive(Clone)]
pub struct MasterSpec {
    pub auth: MasterAuth,
    /// `ConnectTimeout`, whole seconds, at least 1.
    pub connect_timeout: Duration,
    /// Set on the master only; names from [`ASKPASS_ENV`], anything else is refused.
    pub env: Vec<(OsString, OsString)>,
}

/// Names only: the token in `env` is a capability.
impl std::fmt::Debug for MasterSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<_> = self.env.iter().map(|(k, _)| k).collect();
        f.debug_struct("MasterSpec")
            .field("auth", &self.auth)
            .field("connect_timeout", &self.connect_timeout)
            .field("env", &names)
            .finish()
    }
}

/// The master's arguments (the program is the endpoint's ssh, run by `SshEndpoint::command`):
/// `-o ControlMaster=yes -o ControlPath=<own> -o ControlPersist=no -o BatchMode=no
/// -o NumberOfPasswordPrompts=1 [-o ForkAfterAuthentication=no] -o ConnectTimeout=<n>
/// -o LogLevel=ERROR -E <log> -o VisualHostKey=no -o FingerprintHash=sha256
/// -o StrictHostKeyChecking=<v> <auth words> -N <target>`, `<log>` being
/// [`ControlMaster::log_path`]. Command-line words win over every config file, and for a repeated
/// option the first one wins, so vr-ide's words come before the target words.
///
/// Refused: a control master that is not vr-ide's own, no target, a host word that starts with
/// `-`, any word before the host other than `-p <port>` and `-l <user>` pairs, a key path that
/// is not absolute.
pub fn master_argv(
    cm: &ControlMaster,
    ep: &SshEndpoint,
    spec: &MasterSpec,
    ver: SshVersion,
    host_key: HostKeyCheck,
) -> Result<Vec<OsString>, MasterError> {
    let sock = cm.socket().ok_or(MasterError::NotOwned)?;
    let log = cm.log_path().ok_or(MasterError::NotOwned)?;
    let target: Vec<OsString> = ep.target_words().collect();
    let (host, rest) = target
        .split_last()
        .ok_or(MasterError::BadWord("no target"))?;
    if host.is_empty() || host.as_encoded_bytes().starts_with(b"-") {
        return Err(MasterError::BadWord("the host word starts with -"));
    }
    if !port_user_pairs(rest) {
        return Err(MasterError::BadWord("a target word is not allowed"));
    }
    let mut v = Vec::new();
    argv::opt(&mut v, "ControlMaster=yes");
    argv::opt(&mut v, argv::control_path_value(sock));
    argv::opt(&mut v, "ControlPersist=no");
    argv::opt(&mut v, "BatchMode=no");
    argv::opt(&mut v, "NumberOfPasswordPrompts=1");
    if ver >= FORK_OPTION_FROM {
        argv::opt(&mut v, "ForkAfterAuthentication=no");
    }
    argv::opt(
        &mut v,
        format!("ConnectTimeout={}", spec.connect_timeout.as_secs().max(1)),
    );
    argv::opt(&mut v, "LogLevel=ERROR");
    v.push("-E".into());
    v.push(log.into());
    argv::opt(&mut v, "VisualHostKey=no");
    argv::opt(&mut v, "FingerprintHash=sha256");
    argv::opt(&mut v, host_key.word());
    match &spec.auth {
        MasterAuth::Password => {}
        MasterAuth::Key(file) => {
            if !file.is_absolute() {
                return Err(MasterError::BadWord("the key path is not absolute"));
            }
            v.push("-i".into());
            v.push(file.into());
            argv::opt(&mut v, "IdentitiesOnly=yes");
            argv::opt(&mut v, "PasswordAuthentication=no");
            argv::opt(&mut v, "KbdInteractiveAuthentication=no");
        }
        MasterAuth::Default => {
            argv::opt(&mut v, "PasswordAuthentication=no");
            argv::opt(&mut v, "KbdInteractiveAuthentication=no");
        }
    }
    v.push("-N".into());
    if forbidden_word(&v, true).is_some() {
        return Err(MasterError::BadWord("an option word is not allowed"));
    }
    v.extend(target);
    Ok(v)
}

/// The words before the host are only `-p <1..65535>` and `-l <user>` pairs, the user not
/// empty and not starting with `-` (an allow list: any other option could move the socket,
/// the config, the log or the login).
fn port_user_pairs(words: &[OsString]) -> bool {
    words.chunks(2).all(|pair| match pair {
        [flag, value] if flag == "-p" => value
            .to_str()
            .filter(|v| !v.is_empty() && v.len() <= 5 && v.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|v| v.parse::<u32>().ok())
            .is_some_and(|p| (1..=65535).contains(&p)),
        [flag, value] if flag == "-l" => {
            let v = value.as_encoded_bytes();
            !v.is_empty() && !v.starts_with(b"-")
        }
        _ => false,
    })
}

/// Why a master ended before its socket answered. Only an exit code of 255 is read further, and
/// the host key classes only from ssh's own local lines ([`OwnLines`], [`classify_exit`]);
/// anything not recognised is `Other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MasterExit {
    /// ssh's `REMOTE HOST IDENTIFICATION HAS CHANGED` warning, then its refusal: blocking, there
    /// is no way to accept it. Also when an SSHFP warning came before it: known_hosts holds
    /// another key for the host.
    HostKeyChanged,
    /// `Host key verification failed.` after ssh's line that the host's SSHFP record in DNS does
    /// not match the key it sent (`VerifyHostKeyDNS`), with no changed-key warning after it:
    /// blocking, like a changed key, but known_hosts has no line to remove.
    HostKeyDnsMismatch,
    /// `Host key verification failed.` without the changed-key warning: an unknown key was
    /// refused (the askpass answer was no, or `StrictHostKeyChecking=yes`).
    HostKeyFailed,
    /// `Permission denied (…)` or too many authentication failures.
    AuthFailed,
    /// `Connection refused`.
    Refused,
    /// The connection timed out, or the socket did not answer before the deadline.
    Timeout,
    /// Exit 0 while another process answers on the socket: a config forked the master away.
    /// That process was sent `-O exit`.
    ForkedAway,
    /// Anything else: the exit code, `None` for a signal or a cancel.
    Other(Option<i32>),
}

/// The start of ssh's own changed-key warning line.
const CHANGED_KEY_LINE: &str = "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!";
/// ssh's own line when it refuses a host key.
const HOST_KEY_FAILED_LINE: &str = "Host key verification failed.";
/// ssh's own last line of its changed-key warning when the host's SSHFP record in DNS does not
/// match the key the host sent.
const SSHFP_UPDATE_LINE: &str =
    "Update the SSHFP RR in DNS with the new host key to get rid of this message.";

/// Whether ssh's own lines ([`OwnLines`]), read when its unknown-host-key question arrives, hold
/// ssh's warning that the host's SSHFP record in DNS does not match the key: a whole line equal
/// to ssh's SSHFP line, or one starting with its changed-key line. ssh writes that warning before
/// it starts askpass, and the question itself is the same as with no SSHFP record at all. A
/// match only ever refuses, so no line is skipped as possibly the server's. Never given the
/// master's stderr: a jump host's banner there may hold the same lines.
pub fn host_key_dns_mismatch(own: &[u8]) -> bool {
    String::from_utf8_lossy(own)
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .any(|l| l == SSHFP_UPDATE_LINE || l.starts_with(CHANGED_KEY_LINE))
}

/// The file that holds the other key of a [`MasterExit::HostKeyChanged`] host, from ssh's own
/// lines ([`OwnLines`]) before its refusal: `Offending <type> key in <file>:<line>`. `None` when
/// they do not say it; a file name with bytes ssh escapes or that are not UTF-8 is not restored.
pub fn changed_key_file(own: &[u8]) -> Option<PathBuf> {
    let text = String::from_utf8_lossy(own);
    let before = text.lines().map(|l| l.trim_end_matches('\r'));
    let before: Vec<&str> = before.take_while(|l| *l != HOST_KEY_FAILED_LINE).collect();
    before.iter().rev().find_map(|l| {
        let (_, at) = l.strip_prefix("Offending ")?.split_once(" key in ")?;
        let (file, _line) = at.rsplit_once(':')?;
        Some(PathBuf::from(file))
    })
}

/// Words with which ssh introduces text the server chose: a disconnect reason, the server's
/// method list, its algorithm offer. That text may hold newlines, so a line holding one of these
/// and every line after it may be the server's.
const SERVER_TEXT: [&str; 4] = [
    "Received disconnect from ",
    "Disconnected from ",
    "Permission denied (",
    "Their offer: ",
];

/// Reads why a master ended from its exit code, the tail of ssh's own lines ([`OwnLines`]) and
/// the tail of its stderr.
///
/// The host key classes (SEC-S2-18) are read only from `own`, never from `stderr`, where a
/// ProxyJump child prints a jump host's banner: from the lines before the first one that holds
/// [`SERVER_TEXT`] (the target's logged disconnect reason), and none at all from a tail cut at
/// its start (it may have lost that line). Before ssh's refusal line, the last of its warning
/// lines names the class: its changed-key line `HostKeyChanged`, its SSHFP line
/// `HostKeyDnsMismatch`. A refused login may still be read from either, server text included: a
/// wrong match there only stops automation.
pub fn classify_exit(code: Option<i32>, own: &[u8], stderr: &[u8]) -> MasterExit {
    if code != Some(255) {
        return MasterExit::Other(code);
    }
    let own_text = String::from_utf8_lossy(own);
    let own_lines: Vec<&str> = own_text.lines().map(|l| l.trim_end_matches('\r')).collect();
    let stderr_text = String::from_utf8_lossy(stderr);
    let lines: Vec<&str> = (own_lines.iter().copied())
        .chain(stderr_text.lines().map(|l| l.trim_end_matches('\r')))
        .collect();
    let has = |needle: &str| lines.iter().any(|l| l.contains(needle));
    let own_end = if own.len() >= super::process::STDERR_TAIL {
        0
    } else {
        own_lines
            .iter()
            .position(|l| SERVER_TEXT.iter().any(|s| l.contains(s)))
            .unwrap_or(own_lines.len())
    };
    let own = own_lines.get(..own_end).unwrap_or_default();
    let refused = own.iter().position(|l| *l == HOST_KEY_FAILED_LINE);
    if let Some(at) = refused {
        let before = own.get(..at).unwrap_or_default();
        // ssh prints its SSHFP block before it checks known_hosts, so a changed known_hosts
        // key's block comes after it: the last warning line decides.
        let last = before
            .iter()
            .rev()
            .copied()
            .find(|l| *l == SSHFP_UPDATE_LINE || l.starts_with(CHANGED_KEY_LINE));
        match last {
            Some(SSHFP_UPDATE_LINE) => MasterExit::HostKeyDnsMismatch,
            Some(_) => MasterExit::HostKeyChanged,
            None => MasterExit::HostKeyFailed,
        }
    } else if lines
        .iter()
        .any(|l| l.starts_with("Permission denied (") || l.contains(": Permission denied ("))
        || has("Too many authentication failures")
    {
        MasterExit::AuthFailed
    } else if has(": Connection refused") {
        MasterExit::Refused
    } else if has(": Connection timed out") || has("Connection timed out during banner exchange") {
        MasterExit::Timeout
    } else {
        MasterExit::Other(code)
    }
}

/// ssh's own lines of a master: the file [`ControlMaster::log_path`] it writes them to (`-E`).
///
/// ssh sends every line it prints itself (its warnings, its refusal, its errors) there instead of
/// to stderr. A ProxyJump child is not given `-E` and keeps the stderr it shares with the master,
/// so a jump host's banner, which a jump ssh prints straight to its stderr, never lands in this
/// file; nor can a config or a server choose the file. Read only for the host key classes and an
/// explicit Details view; never logged.
#[derive(Clone)]
pub struct OwnLines {
    file: Arc<fs::File>,
}

impl OwnLines {
    /// Removes the file an earlier master left at `path` and makes it new (0600), so ssh appends
    /// to vr-ide's own file and this master never reads another master's lines.
    fn fresh(path: &Path) -> io::Result<Self> {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .append(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        Ok(Self {
            file: Arc::new(file),
        })
    }

    /// The last [`process::STDERR_TAIL`] bytes ssh wrote to the file up to this call. ssh
    /// writes each line with its own write(2), so a line written before ssh started askpass is
    /// there when its question arrives.
    pub fn read(&self) -> Vec<u8> {
        let len = self.file.metadata().map_or(0, |m| m.len());
        let keep = u64::try_from(process::STDERR_TAIL).unwrap_or(u64::MAX);
        let start = len.saturating_sub(keep);
        let mut buf = vec![0u8; usize::try_from(len - start).unwrap_or(0)];
        let mut got = 0;
        while let Some(rest) = buf.get_mut(got..).filter(|r| !r.is_empty()) {
            let at = start + u64::try_from(got).unwrap_or(0);
            match self.file.read_at(rest, at) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        buf.truncate(got);
        buf
    }
}

/// How [`Master::end`] ended the master.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MasterEnd {
    /// It was gone already, or `-O exit` ended it.
    Exited,
    /// SIGTERM to its process group ended it.
    Terminated,
    /// SIGKILL to its process group.
    Killed,
}

/// Why no master was started. Texts are fixed; `tail` is sanitized ssh output for Details.
#[derive(Clone, PartialEq, Eq, thiserror::Error)]
pub enum MasterError {
    #[error("ssh could not be run: install the OpenSSH client")]
    NoSsh,
    #[error("saved SSH connections need OpenSSH 8.4 or newer{}", found_text(.version))]
    TooOld { version: Option<String> },
    #[error("ssh could not read its configuration for this host (see Details)")]
    Config { code: Option<i32>, tail: String },
    #[error("the ssh control socket is not vr-ide's own")]
    NotOwned,
    #[error("an ssh argument was refused: {0}")]
    BadWord(&'static str),
    #[error("an ssh master already answers on vr-ide's control socket")]
    Running,
    #[error("the ssh master could not be started")]
    Spawn,
    #[error("the ssh master start was cancelled")]
    Cancelled,
}

fn found_text(v: &Option<String>) -> String {
    match v {
        Some(v) => format!(" (found {v})"),
        None => " (its version could not be read)".into(),
    }
}

/// `tail` holds ssh output: sizes only.
impl std::fmt::Debug for MasterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSsh => f.write_str("NoSsh"),
            Self::TooOld { version } => f.debug_struct("TooOld").field("version", version).finish(),
            Self::Config { code, tail } => f
                .debug_struct("Config")
                .field("code", code)
                .field("tail_len", &tail.len())
                .finish(),
            Self::NotOwned => f.write_str("NotOwned"),
            Self::BadWord(why) => f.debug_tuple("BadWord").field(why).finish(),
            Self::Running => f.write_str("Running"),
            Self::Spawn => f.write_str("Spawn"),
            Self::Cancelled => f.write_str("Cancelled"),
        }
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// The one thread every master is forked from; it lives as long as the process, so
/// `PR_SET_PDEATHSIG` fires only when vr-ide itself ends.
fn spawner() -> Option<&'static Sender<Job>> {
    static SPAWNER: OnceLock<Option<Sender<Job>>> = OnceLock::new();
    SPAWNER
        .get_or_init(|| {
            let (tx, rx) = mpsc::channel::<Job>();
            thread::Builder::new()
                .name("vr-remote-master-spawner".into())
                .spawn(move || {
                    for job in rx {
                        job();
                    }
                })
                .ok()?;
            Some(tx)
        })
        .as_ref()
}

fn spawn_on_spawner(cmd: Command) -> io::Result<Proc> {
    let (tx, rx) = mpsc::channel();
    let job: Job = Box::new(move || {
        let _ = tx.send(process::spawn_session(cmd));
    });
    spawner()
        .ok_or_else(|| io::Error::other("no spawner thread"))?
        .send(job)
        .map_err(|_| io::Error::other("spawner thread gone"))?;
    rx.recv()
        .map_err(|_| io::Error::other("spawner thread gone"))?
}

/// Makes the log file new, then runs `start`; when it fails the file goes again, so the socket
/// folder can still be removed.
fn with_fresh_log<T>(
    log: &Path,
    start: impl FnOnce() -> io::Result<T>,
) -> Result<(OwnLines, T), MasterError> {
    let own = OwnLines::fresh(log).map_err(|_| MasterError::Spawn)?;
    let Ok(started) = start() else {
        let _ = fs::remove_file(log);
        return Err(MasterError::Spawn);
    };
    Ok((own, started))
}

/// Starts the headless master: `ssh -V` (refused below [`MIN_VERSION`]), `ssh -G -N` for the
/// host key word, then the [`master_argv`] child with `spec.env` on the spawner thread. A socket
/// a dead master left at vr-ide's path is removed first; a live one is refused. Returns at once;
/// [`Master::wait_up`] waits for the login. Each of those runs gives up at `cancel`
/// (`Cancelled`), and nothing is started once it is set.
pub fn spawn_master(
    ep: &SshEndpoint,
    cm: &ControlMaster,
    spec: &MasterSpec,
    cancel: &AtomicBool,
) -> Result<Master, MasterError> {
    if spec
        .env
        .iter()
        .any(|(k, _)| !ASKPASS_ENV.iter().any(|a| k == a))
    {
        return Err(MasterError::BadWord(
            "an environment variable is not allowed",
        ));
    }
    let cancelled = || cancel.load(Ordering::Relaxed);
    if cancelled() {
        return Err(MasterError::Cancelled);
    }
    let version = ssh_version(ep, cancel)?;
    let config = master_config(ep, cancel)?;
    let words = master_argv(cm, ep, spec, version, config.host_key)?;
    let running = cm.running_pid(ep, cancel).is_some();
    if cancelled() {
        return Err(MasterError::Cancelled);
    }
    if running {
        return Err(MasterError::Running);
    }
    cm.remove_stale_socket();
    let log = cm.log_path().ok_or(MasterError::NotOwned)?;
    let mut cmd = ep.command(&words);
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    let (own, proc) = with_fresh_log(&log, || spawn_on_spawner(cmd))?;
    Ok(Master {
        proc,
        own,
        config,
        version,
    })
}

/// A running headless master. Dropping it sends SIGTERM to its process group; [`Master::end`]
/// is the orderly way.
pub struct Master {
    proc: Proc,
    own: OwnLines,
    config: MasterConfig,
    version: SshVersion,
}

impl Master {
    pub fn pid(&self) -> i32 {
        self.proc.pid()
    }

    /// The `ssh -G -N` read the argv was built from.
    pub fn config(&self) -> &MasterConfig {
        &self.config
    }

    pub fn version(&self) -> SshVersion {
        self.version
    }

    /// The exit code once the master is gone (`Some(None)` after a signal), `None` while it runs.
    pub fn exited(&self) -> Option<Option<i32>> {
        self.proc.wait_timeout(Duration::ZERO)
    }

    /// Waits until this master answers on vr-ide's socket (`-O check` naming this pid), it ends,
    /// `deadline` passes (`Timeout`) or `cancel` is set (`Other(None)`). A master that ended is
    /// read by [`classify_exit`]; one that exits 0 while another process answers on the socket,
    /// or that answers with another pid, forked away (`-O exit` is sent to it). After an error
    /// the caller ends the master with [`Master::end`].
    pub fn wait_up(
        &self,
        cm: &ControlMaster,
        ep: &SshEndpoint,
        deadline: Duration,
        cancel: &AtomicBool,
    ) -> Result<(), MasterExit> {
        let end = Instant::now() + deadline;
        loop {
            if let Some(code) = self.proc.wait_timeout(UP_POLL) {
                return Err(self.gone(code, cm, ep));
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(MasterExit::Other(None));
            }
            match cm.running_pid(ep, cancel) {
                Some(Some(pid)) if pid == self.pid() => return Ok(()),
                Some(_) => {
                    cm.send_exit(ep, END_STEP);
                    return Err(MasterExit::ForkedAway);
                }
                None => {}
            }
            if Instant::now() >= end {
                return Err(MasterExit::Timeout);
            }
        }
    }

    fn gone(&self, code: Option<i32>, cm: &ControlMaster, ep: &SshEndpoint) -> MasterExit {
        if code == Some(0) {
            if cm.running_pid(ep, &AtomicBool::new(false)).is_some() {
                cm.send_exit(ep, END_STEP);
                return MasterExit::ForkedAway;
            }
            return MasterExit::Other(code);
        }
        classify_exit(code, &self.own.read(), &self.proc.stderr_tail())
    }

    /// Ends the master in order: `-O exit`, up to [`END_STEP`], SIGTERM to its process group,
    /// [`END_STEP`], SIGKILL; then removes the socket and the socket folder (SEC-S2-21). The
    /// exit code 255 that `-O exit` leaves is a clean end.
    pub fn end(self, ep: &SshEndpoint, cm: &ControlMaster) -> MasterEnd {
        let how = self.stop(ep, cm);
        cm.remove_socket_dir();
        how
    }

    /// [`Master::end`] without removing the socket folder, for a master started again in it.
    pub(crate) fn stop(&self, ep: &SshEndpoint, cm: &ControlMaster) -> MasterEnd {
        if self.exited().is_some() {
            return MasterEnd::Exited;
        }
        cm.send_exit(ep, END_STEP);
        if self.proc.wait_timeout(END_STEP).is_some() {
            return MasterEnd::Exited;
        }
        self.proc.signal_group(Signal::TERM);
        if self.proc.wait_timeout(END_STEP).is_some() {
            return MasterEnd::Terminated;
        }
        self.proc.signal_group(Signal::KILL);
        let _ = self.proc.wait_timeout(END_STEP);
        MasterEnd::Killed
    }

    /// What the master printed, for an explicit Details view through `error::details`; never
    /// logged: the last bytes of its stderr (a ProxyJump or `ProxyCommand` child's output, a jump
    /// host's banner included, trimmed from its front so that ssh's own lines fit in Details), then the
    /// last bytes of ssh's own lines ([`OwnLines`]). Waits up
    /// to 2 s for stderr to end, so call it once the master is gone.
    pub fn stderr_tail(&self) -> Vec<u8> {
        let mut out = self.proc.stderr_tail();
        let own = self.own.read();
        // Details keeps only its first DETAILS_MAX bytes, measured after sanitizing, which grows a
        // raw byte up to 4x (a C1 character becomes `<U+XXXX>`): stderr gives way so that ssh's own
        // lines, which come last, always fit.
        let room = crate::error::DETAILS_MAX.saturating_sub(own.len() + 1) / 4;
        if out.len() > room {
            out.drain(..out.len() - room);
        }
        if !own.is_empty() && !out.is_empty() && !out.ends_with(b"\n") {
            out.push(b'\n');
        }
        out.extend_from_slice(&own);
        out
    }

    /// ssh's own lines while the master runs, for [`host_key_dns_mismatch`] when its host key
    /// question arrives; never logged.
    pub fn own_lines_now(&self) -> OwnLines {
        self.own.clone()
    }
}

impl Drop for Master {
    fn drop(&mut self) {
        // A no-op once the master was reaped (ended, or exited by itself).
        self.proc.signal_group(Signal::TERM);
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn a_failed_start_leaves_no_log_file() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let got = with_fresh_log(&log, || Err::<(), _>(io::Error::other("no ssh")));
        assert!(matches!(got, Err(MasterError::Spawn)));
        assert!(!log.exists(), "the log goes with the failed start");
        let ok = with_fresh_log(&log, || Ok(7));
        assert!(ok.is_ok() && log.exists());
    }

    /// `ssh -G` prints an IPv6 address as typed, but ssh asks for and stores it in lower case.
    #[test]
    fn a_host_name_is_read_in_lower_case_as_ssh_uses_it() {
        let out = b"user Dev\nhostname 2001:DB8::1\nport 2222\n";
        let names = parse_master_config(out).names.unwrap();
        assert_eq!(names.hostname, "2001:db8::1");
        assert_eq!(names.user, "Dev", "a login name keeps its case");
    }

    /// The lines OpenSSH 10.2p1 writes for a changed key, with a warning about the address before.
    #[test]
    fn the_file_of_a_changed_key_is_the_one_ssh_names_before_its_refusal() {
        let lines = |file: &str| {
            format!(
                "Offending key for IP in /home/user/.ssh/known_hosts:9\r\n\
                 {CHANGED_KEY_LINE}     @\r\n\
                 Add correct host key in /home/user/.ssh/known_hosts to get rid of this message.\r\n\
                 Offending ED25519 key in {file}:12\r\n  remove with:\r\n  \
                 ssh-keygen -f '{file}' -R '[host.example]:2222'\r\n\
                 {HOST_KEY_FAILED_LINE}\r\nOffending RSA key in /after:1\r\n"
            )
        };
        for file in [
            "/home/user/.ssh/known_hosts",
            "/etc/ssh/ssh_known_hosts",
            "/srv/my: keys/hosts key in 2",
        ] {
            let got = changed_key_file(lines(file).as_bytes());
            assert_eq!(got.as_deref(), Some(Path::new(file)));
        }
        let unnamed = format!("{CHANGED_KEY_LINE}     @\r\n{HOST_KEY_FAILED_LINE}\r\n");
        for own in [unnamed.as_str(), "Offending ED25519 key in nowhere\r\n", ""] {
            assert_eq!(changed_key_file(own.as_bytes()), None, "{own:?}");
        }
    }

    #[test]
    fn own_lines_read_keeps_the_last_tail_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        fs::write(&path, "an earlier master's line\n").unwrap();
        let own = OwnLines::fresh(&path).unwrap();
        assert!(own.read().is_empty(), "an earlier master's lines are gone");
        let mut ssh = fs::OpenOptions::new().append(true).open(&path).unwrap();
        ssh.write_all(b"first\r\n").unwrap();
        assert_eq!(own.read(), b"first\r\n");
        ssh.write_all(&vec![b'x'; process::STDERR_TAIL]).unwrap();
        let got = own.read();
        assert_eq!(got.len(), process::STDERR_TAIL);
        assert!(got.iter().all(|b| *b == b'x'));
        // The next master's file starts empty; this handle keeps reading its own.
        let next = OwnLines::fresh(&path).unwrap();
        assert!(next.read().is_empty());
        assert_eq!(own.read().len(), process::STDERR_TAIL);
        // A folder in its place: no file, so no master.
        let blocked = dir.path().join("blocked");
        fs::create_dir(&blocked).unwrap();
        assert!(OwnLines::fresh(&blocked).is_err());
    }
}
