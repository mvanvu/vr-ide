//! The three remote scripts and the rules for their arguments (SEC-R1, SEC-R2, SEC-R3).
//!
//! Each script is a compile-time constant: one line of POSIX sh, ASCII, without `'`, `!`, a
//! backslash or a newline, so a bash, dash, fish or csh login shell passes it unchanged inside
//! single quotes. The only variable parts are positional arguments that match
//! `[A-Za-z0-9._/:=-]{1,256}`: the install folder (`abs:<path>` / `home:<rel>`), the version id,
//! the sha256, the size, a non-secret temp id and `root=1`. No host name, server path, secret,
//! nonce or typed text is ever an argument; the launch nonce goes on stdin. [`RemoteCommand`] is
//! the only place a script and its arguments are put together.
//!
//! Every script refuses an install folder (or its version folder) that is a link, not a folder,
//! owned by another uid or writable by group/others, and a parent up to `$HOME` (and `$HOME`)
//! that is a link, owned by someone other than the uid or root, or writable by group/others
//! without the sticky bit. These checks run on every probe, upload and launch.
//!
//! Exit codes: 40 missing, 41 size or sha256 mismatch, 42 unsafe folder, 43 a parent folder
//! missing, 44 no hasher, 45 no space, 46 folder not writable, 126 noexec (the shell's own code for a failed `exec`). Answer
//! lines start with [`TAG`]; other output (a login banner) is ignored.

use std::ffi::OsString;

use crate::builds::CompiledBuild;
use crate::error::ConnectError;

/// Prefix of every answer line.
pub const TAG: &str = "vride1:";

pub const EXIT_MISSING: i32 = 40;
pub const EXIT_MISMATCH: i32 = 41;
pub const EXIT_BAD_DIR: i32 = 42;
pub const EXIT_NO_PARENT: i32 = 43;
pub const EXIT_NO_HASHER: i32 = 44;
pub const EXIT_NO_SPACE: i32 = 45;
pub const EXIT_NOT_WRITABLE: i32 = 46;
pub const EXIT_NOEXEC: i32 = 126;

/// Longest argument.
pub const ARG_MAX: usize = 256;

/// Shared start: no globbing, private umask, the uid, `$HOME` without a trailing `/`, the install
/// folder `D` from `$1`, the version folder `V`, the helper `F` and the expected sha256 `Z` (a
/// function sees its own positional parameters, not the script's).
macro_rules! prelude {
    () => {
        r#"set -f; umask 077; U=$(id -u); H=${HOME%/}; case $HOME in /*) ;; *) exit 42;; esac; case $1 in abs:/*) D=${1#abs:};; home:?*) D=$H/${1#home:};; *) exit 42;; esac; V=$D/$2; F=$V/vr-server; Z=$3; "#
    };
}

/// `c`: own folder (not a link, a folder, owner = uid, no group/other write). `o`: parent
/// (owner uid or root, no group/other write unless sticky). `w`: every parent of `$1` up to
/// `$HOME` is no link, exists (else status 3) and passes `o`, then `$HOME` itself passes `o`. `k`: the first hasher whose
/// `command -v` path is absolute (`K`, `X`). `s`: the sha256 of a file into `S`.
macro_rules! checks {
    () => {
        r#"c() { [ -h "$1" ] && return 1; [ -d "$1" ] || return 1; set -- $(ls -ldn -- "$1"); [ "$3" = "$U" ] || return 1; case $1 in d????-??-*) return 0;; esac; return 1; }; o() { set -- $(ls -ldn -- "$1"); case $3 in "$U"|0) ;; *) return 1;; esac; case $1 in d????-??-*|d????????[tT]*) return 0;; esac; return 1; }; w() { x=$1; while :; do x=${x%/*}; [ -z "$x" ] && return 0; [ "$x" = "$H" ] && break; [ -h "$x" ] && return 1; [ -e "$x" ] || return 3; o "$x" || return 1; done; o "$H/."; }; k() { for n in sha256sum shasum openssl; do X=$(command -v $n 2>/dev/null) || continue; case $X in /*) K=$n; return 0;; esac; done; K=none; return 1; }; s() { S=; case $K in openssl) set -- $("$X" dgst -sha256 <"$1");; shasum) set -- $("$X" -a 256 <"$1");; *) set -- $("$X" <"$1");; esac; for f; do S=$f; [ $K = openssl ] || break; done; [ -n "$S" ]; }; "#
    };
}

/// `PROBE <dir> <verid> <sha>` → `vride1: os=… arch=… state=ok|missing|mismatch|badperm|noparent
/// hasher=sha256sum|shasum|openssl|none`. Creates and changes nothing.
pub const PROBE: &str = concat!(
    prelude!(),
    checks!(),
    r#"p() { w "$D" || { [ $? = 3 ] && { echo noparent; return; }; echo badperm; return; }; [ -e "$D" ] || [ -h "$D" ] || { echo missing; return; }; c "$D" || { echo badperm; return; }; [ -e "$V" ] || [ -h "$V" ] || { echo missing; return; }; c "$V" || { echo badperm; return; }; [ -e "$F" ] || [ -h "$F" ] || { echo missing; return; }; [ -h "$F" ] && { echo mismatch; return; }; [ -f "$F" ] || { echo mismatch; return; }; [ $K = none ] && { echo mismatch; return; }; s "$F" && [ "$S" = "$Z" ] && { echo ok; return; }; echo mismatch; }; k; os=$(uname -s); ar=$(uname -m); st=$(p); echo "vride1: os=$os arch=$ar state=$st hasher=$K""#
);

/// `UPLOAD <dir> <verid> <sha> <size> <tmpid>`, the helper's bytes on stdin. Folders are made
/// with a plain `mkdir` (never `-p`, which would follow a link) and checked after (a failed
/// `mkdir` is a full disk when its parent is writable, else not writable); the bytes go
/// to `.vr-server.tmp.<tmpid>` created with noclobber, are checked for size and sha256, made
/// 0500 and renamed onto `vr-server`. A trap removes the temp file on every exit; temp files of
/// earlier attempts (older than 10 minutes, so a concurrent installer's file is kept) are removed.
pub const UPLOAD: &str = concat!(
    prelude!(),
    checks!(),
    r#"w "$D" || { [ $? = 3 ] && exit 43; exit 42; }; k || exit 44; mkdir "$D" 2>/dev/null; [ -e "$D" ] || [ -h "$D" ] || { P=${D%/*}; [ -w "${P:-/}" ] || exit 46; exit 45; }; c "$D" || exit 42; mkdir "$V" 2>/dev/null; [ -e "$V" ] || [ -h "$V" ] || { [ -w "$D" ] || exit 46; exit 45; }; c "$V" || exit 42; find "$V" -maxdepth 1 -type f -name .vr-server.tmp.* -mmin +10 -exec rm -f -- {} + 2>/dev/null; t=$V/.vr-server.tmp.$5; r() { rm -f -- "$t"; }; trap r EXIT; trap "exit 1" HUP INT TERM PIPE; set -C; cat >"$t" || { [ -w "$V" ] || exit 46; exit 45; }; set +C; n=$(wc -c <"$t"); [ $n -eq $4 ] || exit 41; s "$t" && [ "$S" = "$3" ] || exit 41; chmod 0500 "$t" || exit 46; [ -h "$F" ] && rm -f -- "$F"; [ -d "$F" ] && exit 42; mv -f -- "$t" "$F" || exit 46; echo "vride1: ok""#
);

/// `LAUNCH <dir> <verid> <sha> [root=1]`: the same folder checks and the checksum again, then
/// `exec` of the helper in the same shell, so what runs is what was just verified (SEC-R2).
pub const LAUNCH: &str = concat!(
    prelude!(),
    checks!(),
    r#"w "$D" || { [ $? = 3 ] && exit 43; exit 42; }; [ -e "$D" ] || [ -h "$D" ] || exit 40; c "$D" || exit 42; [ -e "$V" ] || [ -h "$V" ] || exit 40; c "$V" || exit 42; [ -h "$F" ] && exit 41; [ -f "$F" ] || exit 40; k || exit 44; s "$F" && [ "$S" = "$3" ] || exit 41; A=; [ "$4" = root=1 ] && A=--allow-root; exec "$F" --stdio $A"#
);

/// `UNINSTALL <dir>` (Forget SSH target, AC-S7): removes what vr-ide put in the install folder
/// and nothing else, then the folder itself only when it is left empty. Only a version folder
/// named `<version>-<12 hex>` that holds a `vr-server` file loses that file, its `log` and its
/// upload temp files (then the folder, if empty); the helper's `install-id` and its temp files
/// go. The same folder checks as every script: an unsafe install folder is refused (42) and
/// nothing is removed; a missing folder is already uninstalled. A link is never followed.
pub const UNINSTALL: &str = concat!(
    prelude!(),
    checks!(),
    r#"w "$D" || { [ $? = 3 ] && { echo "vride1: ok"; exit 0; }; exit 42; }; [ -e "$D" ] || [ -h "$D" ] || { echo "vride1: ok"; exit 0; }; c "$D" || exit 42; set +f; set -- "$D"/*; set -f; for v; do [ -h "$v" ] && continue; c "$v" || continue; case ${v##*/} in *-????????????) ;; *) continue;; esac; [ -h "$v/vr-server" ] && continue; [ -f "$v/vr-server" ] || continue; rm -f -- "$v/vr-server" "$v/log"; set +f; rm -f -- "$v"/.vr-server.tmp.*; set -f; rmdir -- "$v" 2>/dev/null; done; [ -h "$D/install-id" ] || rm -f -- "$D/install-id"; set +f; rm -f -- "$D"/.install-id.*; set -f; rmdir -- "$D" 2>/dev/null; echo "vride1: ok""#
);

/// Every script, for the rule tests.
pub const ALL: [(&str, &str); 4] = [
    ("PROBE", PROBE),
    ("UPLOAD", UPLOAD),
    ("LAUNCH", LAUNCH),
    ("UNINSTALL", UNINSTALL),
];

/// Whether a script obeys the character rules.
pub fn script_ok(s: &str) -> bool {
    s.is_ascii() && !s.contains(['\'', '!', '\\', '\n', '\r'])
}

/// Whether `s` may be a positional argument.
pub fn arg_ok(s: &str) -> bool {
    (1..=ARG_MAX).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_/:=".contains(&b))
}

/// The remote command of one channel: a constant script plus checked arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCommand {
    script: &'static str,
    args: Vec<String>,
}

impl RemoteCommand {
    fn new(script: &'static str, args: Vec<String>) -> Result<Self, ConnectError> {
        if !script_ok(script) || !args.iter().all(|a| arg_ok(a)) {
            return Err(ConnectError::BadInstallDir);
        }
        Ok(RemoteCommand { script, args })
    }

    pub fn script(&self) -> &'static str {
        self.script
    }

    pub fn args(&self) -> &[String] {
        &self.args
    }

    /// `exec sh -c '<script>' vr-ide <args…>` as ssh words. ssh joins them with spaces and the
    /// remote login shell splits them again: the script is one single-quoted word and the
    /// arguments hold no character any of those shells treats specially.
    pub fn words(&self) -> Vec<OsString> {
        let mut quoted = String::with_capacity(self.script.len() + 2);
        quoted.push('\'');
        quoted.push_str(self.script);
        quoted.push('\'');
        let mut v: Vec<OsString> = vec!["exec".into(), "sh".into(), "-c".into(), quoted.into()];
        v.push("vr-ide".into());
        v.extend(self.args.iter().map(OsString::from));
        v
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn base_args(dir: &InstallDir, build: &CompiledBuild) -> Vec<String> {
    vec![
        dir.arg(),
        crate::builds::version_id(&build.sha256),
        hex(&build.sha256),
    ]
}

pub fn probe(dir: &InstallDir, build: &CompiledBuild) -> Result<RemoteCommand, ConnectError> {
    RemoteCommand::new(PROBE, base_args(dir, build))
}

/// `tmpid` is 16 random hex digits: it only keeps two installers' temp files apart.
pub fn upload(
    dir: &InstallDir,
    build: &CompiledBuild,
    tmpid: &str,
) -> Result<RemoteCommand, ConnectError> {
    let mut a = base_args(dir, build);
    a.push(build.size.to_string());
    a.push(tmpid.to_string());
    RemoteCommand::new(UPLOAD, a)
}

pub fn launch(
    dir: &InstallDir,
    build: &CompiledBuild,
    allow_root: bool,
) -> Result<RemoteCommand, ConnectError> {
    let mut a = base_args(dir, build);
    if allow_root {
        a.push("root=1".into());
    }
    RemoteCommand::new(LAUNCH, a)
}

/// The uninstall of the helper from `dir` ([`UNINSTALL`]): the install folder is its only
/// argument.
pub fn uninstall(dir: &InstallDir) -> Result<RemoteCommand, ConnectError> {
    RemoteCommand::new(UNINSTALL, vec![dir.arg()])
}

/// The helper's install folder on the host, as `remote.install_dir` allows it (SEC-R1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallDir {
    /// Relative to the remote `$HOME` (setting `~/<rel>`).
    Home(String),
    /// An absolute path.
    Abs(String),
}

/// Folders an install dir must not be in, nor be (D19). Same rule as `valid_install_dir` in
/// vr-config (the setting check); crates/vr-ide/src/remote_setting_tests.rs keeps them in step.
const REFUSED_ROOTS: [&str; 4] = ["/tmp", "/var/tmp", "/dev/shm", "/run/user"];

impl Default for InstallDir {
    fn default() -> Self {
        InstallDir::Home(".vr-ide-server".into())
    }
}

impl InstallDir {
    /// `~/<rel>` or `/<abs>` of `[A-Za-z0-9._/-]`, without an empty, `.` or `..` part, not under
    /// a refused root. Anything else is [`ConnectError::BadInstallDir`]; there is no fallback.
    pub fn parse(setting: &str) -> Result<Self, ConnectError> {
        let bad = || ConnectError::BadInstallDir;
        let charset = |s: &str| {
            s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
        };
        let parts_ok = |s: &str| s.split('/').all(|p| !p.is_empty() && p != "." && p != "..");
        let (dir, rest) = if let Some(rel) = setting.strip_prefix("~/") {
            (InstallDir::Home(rel.trim_end_matches('/').to_string()), rel)
        } else if let Some(abs) = setting.strip_prefix('/') {
            let abs = abs.trim_end_matches('/');
            let full = format!("/{abs}");
            if REFUSED_ROOTS
                .iter()
                .any(|r| full == *r || full.starts_with(&format!("{r}/")))
            {
                return Err(bad());
            }
            (InstallDir::Abs(full), abs)
        } else {
            return Err(bad());
        };
        let rest = rest.trim_end_matches('/');
        if rest.is_empty() || !charset(rest) || !parts_ok(rest) || !arg_ok(&dir.arg()) {
            return Err(bad());
        }
        Ok(dir)
    }

    /// The script argument: `home:<rel>` or `abs:<path>`.
    pub fn arg(&self) -> String {
        match self {
            InstallDir::Home(r) => format!("home:{r}"),
            InstallDir::Abs(p) => format!("abs:{p}"),
        }
    }

    /// As the user wrote it: `~/<rel>` or the absolute path.
    pub fn display(&self) -> String {
        match self {
            InstallDir::Home(r) => format!("~/{r}"),
            InstallDir::Abs(p) => p.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build() -> CompiledBuild {
        CompiledBuild {
            triple: "x86_64-unknown-linux-musl",
            sha256: [0xab; 32],
            size: 1234,
        }
    }

    #[test]
    fn ssh_scripts_obey_the_character_rules() {
        for (name, s) in ALL {
            assert!(script_ok(s), "{name} breaks the character rules");
        }
        // The launch and only the launch starts the helper, and it does so with exec.
        assert!(LAUNCH.ends_with(r#"exec "$F" --stdio $A"#));
        assert!(!PROBE.contains("exec ") && !UPLOAD.contains("exec \""));
        assert!(!UPLOAD.contains("mkdir -p") && !LAUNCH.contains("mkdir"));
    }

    #[test]
    fn ssh_every_builder_is_the_constant_plus_checked_args() {
        let d = InstallDir::default();
        let b = build();
        let sha = "ab".repeat(32);
        let ver = crate::builds::version_id(&b.sha256);
        let cases = [
            (
                probe(&d, &b).unwrap(),
                PROBE,
                vec![d.arg(), ver.clone(), sha.clone()],
            ),
            (
                upload(&d, &b, "0123456789abcdef").unwrap(),
                UPLOAD,
                vec![
                    d.arg(),
                    ver.clone(),
                    sha.clone(),
                    "1234".into(),
                    "0123456789abcdef".into(),
                ],
            ),
            (
                launch(&d, &b, false).unwrap(),
                LAUNCH,
                vec![d.arg(), ver.clone(), sha.clone()],
            ),
            (
                launch(&d, &b, true).unwrap(),
                LAUNCH,
                vec![d.arg(), ver, sha, "root=1".into()],
            ),
        ];
        for (cmd, script, args) in cases {
            assert_eq!(cmd.script(), script);
            assert_eq!(cmd.args(), args.as_slice());
            assert!(cmd.args().iter().all(|a| arg_ok(a)));
            let words = cmd.words();
            let mut want: Vec<OsString> = vec![
                "exec".into(),
                "sh".into(),
                "-c".into(),
                format!("'{script}'").into(),
            ];
            want.push("vr-ide".into());
            want.extend(args.iter().map(OsString::from));
            assert_eq!(words, want);
        }
        // A temp id outside the charset is refused before anything is built.
        assert_eq!(upload(&d, &b, "a b"), Err(ConnectError::BadInstallDir));
        assert_eq!(upload(&d, &b, "x;rm"), Err(ConnectError::BadInstallDir));
    }

    #[test]
    fn ssh_arg_rule() {
        assert!(arg_ok("home:.vr-ide-server"));
        assert!(arg_ok("abs:/opt/vr-1.0_x"));
        assert!(arg_ok("root=1"));
        for bad in [
            "", "a b", "a;b", "a'b", "a\"b", "$HOME", "a`b`", "a\\b", "~/x", "a!b", "a\nb", "é",
            "a*b", "a|b", "a&b", "a>b", "(a)",
        ] {
            assert!(!arg_ok(bad), "{bad:?}");
        }
        assert!(arg_ok(&"a".repeat(ARG_MAX)));
        assert!(!arg_ok(&"a".repeat(ARG_MAX + 1)));
    }

    /// Runs [`UNINSTALL`] with `/bin/sh` on this machine, `home` as `$HOME`; its exit code.
    fn run_uninstall(home: &std::path::Path, dir: &InstallDir) -> Option<i32> {
        let cmd = uninstall(dir).unwrap();
        assert_eq!(cmd.args(), [dir.arg()]);
        std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(cmd.script())
            .arg("vr-ide")
            .args(cmd.args())
            .env("HOME", home)
            .output()
            .unwrap()
            .status
            .code()
    }

    /// AC-S7: the uninstall removes the helper, its log, its temp files and its install id, and
    /// the install folder only once nothing else is left in it; a file or folder vr-ide did not
    /// make stays, and an install folder that is a link is refused with nothing removed.
    #[test]
    fn forget_uninstall_script_removes_only_the_helper_files() {
        use std::fs;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let d = InstallDir::default();
        let root = home.join(".vr-ide-server");
        let make = |root: &std::path::Path| {
            let v = root.join("0.1.0-abcdef012345");
            fs::create_dir_all(&v).unwrap();
            for f in ["vr-server", "log", ".vr-server.tmp.0123456789abcdef"] {
                fs::write(v.join(f), "x").unwrap();
            }
            fs::write(root.join("install-id"), [7u8; 16]).unwrap();
            fs::write(root.join(".install-id.ab12"), "x").unwrap();
        };
        // Only vr-ide's files: the whole folder goes.
        make(&root);
        assert_eq!(run_uninstall(&home, &d), Some(0));
        assert!(!root.exists(), "the empty install folder goes");
        // Already gone: nothing to do, still a success.
        assert_eq!(run_uninstall(&home, &d), Some(0));
        // Something of the user's in it: that stays, and so does the folder.
        make(&root);
        fs::write(root.join("notes.txt"), "mine").unwrap();
        fs::create_dir(root.join("mine")).unwrap();
        fs::write(root.join("mine/vr-server"), "mine").unwrap();
        assert_eq!(run_uninstall(&home, &d), Some(0));
        let mut left: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["mine", "notes.txt"]);
        assert_eq!(fs::read_to_string(root.join("mine/vr-server")).unwrap(), "mine");
        // A link as the install folder: refused, its target untouched.
        let elsewhere = home.join("elsewhere");
        fs::remove_dir_all(&root).unwrap();
        make(&elsewhere);
        std::os::unix::fs::symlink(&elsewhere, &root).unwrap();
        assert_eq!(run_uninstall(&home, &d), Some(EXIT_BAD_DIR));
        assert!(elsewhere.join("0.1.0-abcdef012345/vr-server").exists());
        assert!(elsewhere.join("install-id").exists());
    }

    #[test]
    fn ssh_install_dir_rules() {
        assert_eq!(
            InstallDir::parse("~/.vr-ide-server"),
            Ok(InstallDir::default())
        );
        assert_eq!(
            InstallDir::parse("~/a/b/"),
            Ok(InstallDir::Home("a/b".into()))
        );
        assert_eq!(
            InstallDir::parse("/opt/vr"),
            Ok(InstallDir::Abs("/opt/vr".into()))
        );
        assert_eq!(InstallDir::default().arg(), "home:.vr-ide-server");
        assert_eq!(InstallDir::default().display(), "~/.vr-ide-server");
        for bad in [
            "/tmp/x",
            "/tmp",
            "/var/tmp/x",
            "/dev/shm/x",
            "/run/user/1000/x",
            "/run/user",
            "~/a/../b",
            "~/..",
            "~/./a",
            "~/a;b",
            "~/a b",
            "~/a$(id)",
            "~/a`id`",
            "~/a'b",
            "~/a|b",
            "~/a\nb",
            "~",
            "~/",
            "~user/x",
            "relative/x",
            "",
            "/",
            "//x",
            "~//x",
            "/a//b",
            "~/a:b",
            "~/a=b",
        ] {
            assert_eq!(
                InstallDir::parse(bad),
                Err(ConnectError::BadInstallDir),
                "{bad:?}"
            );
        }
        // /tmpx is not under /tmp.
        assert!(InstallDir::parse("/tmpx/a").is_ok());
        assert!(InstallDir::parse(&format!("~/{}", "a".repeat(300))).is_err());
    }
}
