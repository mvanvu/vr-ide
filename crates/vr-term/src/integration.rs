//! Shell integration: bash and zsh start through vr-ide's own start-up scripts, which run the
//! user's files and then mark prompts and commands with OSC 133 (see [`crate::marks`]). The
//! user's files are never changed. Which shells and which argument lists get it follows VS
//! Code's `getShellIntegrationInjection` (src/vs/platform/terminal/node/terminalEnvironment.ts):
//! bash with no arguments or only a login flag gets `--init-file`; zsh with none gets `-i`,
//! with a login flag `-il`, each with ZDOTDIR on vr-ide's folder. Any other shell or argument
//! list starts unchanged.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const BASH: &str = include_str!("shell/vr-ide.bash");
const ZSHENV: &str = include_str!("shell/zsh/zshenv");
const ZPROFILE: &str = include_str!("shell/zsh/zprofile");
const ZSHRC: &str = include_str!("shell/zsh/zshrc");
const ZLOGIN: &str = include_str!("shell/zsh/zlogin");

/// The bash script's name in the folder.
pub(crate) const BASH_FILE: &str = "vr-ide.bash";
/// The folder zsh's ZDOTDIR points at.
pub(crate) const ZSH_DIR: &str = "zsh";

/// How a shell starts with integration: its new arguments and the variables to add.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Injection {
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
}

/// The injection for `shell` started with `args`, scripts written into `dir` first; `None` for
/// a shell or argument list that starts unchanged, or when the scripts cannot be written.
/// `env` is the environment the caller adds; `inherited` reads the rest (ZDOTDIR, HOME).
pub(crate) fn inject(
    dir: &Path,
    shell: &Path,
    args: &[OsString],
    env: &[(OsString, OsString)],
    inherited: impl Fn(&str) -> Option<OsString>,
) -> Option<Injection> {
    let kind = kind(shell)?;
    let login = match args {
        [] => false,
        _ if login_args(args) => true,
        _ => return None,
    };
    let var = |key: &str| {
        env.iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .or_else(|| inherited(key))
            .filter(|v| !v.is_empty())
    };
    let mut add = vec![(OsString::from("VR_IDE_INJECTION"), OsString::from("1"))];
    match kind {
        Shell::Bash => {
            install(dir, &[(BASH_FILE, BASH)]).ok()?;
            if login {
                add.push(("VR_IDE_SHELL_LOGIN".into(), "1".into()));
            }
            Some(Injection {
                args: vec!["--init-file".into(), dir.join(BASH_FILE).into_os_string()],
                env: add,
            })
        }
        Shell::Zsh => {
            let zdir = dir.join(ZSH_DIR);
            install(
                &zdir,
                &[
                    (".zshenv", ZSHENV),
                    (".zprofile", ZPROFILE),
                    (".zshrc", ZSHRC),
                    (".zlogin", ZLOGIN),
                ],
            )
            .ok()?;
            let user = var("ZDOTDIR").or_else(|| var("HOME"))?;
            add.push(("ZDOTDIR".into(), zdir.into_os_string()));
            add.push(("VR_IDE_USER_ZDOTDIR".into(), user));
            Some(Injection {
                args: vec![if login { "-il" } else { "-i" }.into()],
                env: add,
            })
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shell {
    Bash,
    Zsh,
}

/// The shell `path` names, by its file name as VS Code tells it.
fn kind(path: &Path) -> Option<Shell> {
    match path.file_name()?.to_str()? {
        "bash" => Some(Shell::Bash),
        "zsh" => Some(Shell::Zsh),
        _ => None,
    }
}

/// Only `-l` / `--login`, beside any `-i` / `--interactive` (VS Code's
/// `areZshBashFishLoginArgs`).
fn login_args(args: &[OsString]) -> bool {
    let lower = |a: &OsStr| a.to_string_lossy().to_lowercase();
    let rest: Vec<String> = args
        .iter()
        .map(|a| lower(a))
        .filter(|a| a != "-i" && a != "--interactive")
        .collect();
    matches!(rest.as_slice(), [a] if a == "-l" || a == "--login")
}

/// Writes `files` into `dir` (made 0700), each only when its content differs, through a temp
/// file and a rename so a shell starting meanwhile reads the old or the new file whole.
fn install(dir: &Path, files: &[(&str, &str)]) -> std::io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    for (name, body) in files {
        let path = dir.join(name);
        if fs::read(&path).is_ok_and(|old| old == body.as_bytes()) {
            continue;
        }
        let tmp: PathBuf = dir.join(format!(
            ".{name}.{}.{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let written = (|| {
            let mut f = fs::File::create(&tmp)?;
            f.set_permissions(fs::Permissions::from_mode(0o600))?;
            f.write_all(body.as_bytes())?;
            f.sync_all()?;
            fs::rename(&tmp, &path)
        })();
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        written?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    fn none(_: &str) -> Option<OsString> {
        None
    }

    #[test]
    fn bash_with_no_arguments_or_a_login_flag_gets_the_init_file() {
        let dir = tempfile::tempdir().unwrap();
        let plain = inject(dir.path(), Path::new("/bin/bash"), &[], &[], none).unwrap();
        let file = dir.path().join(BASH_FILE);
        assert_eq!(
            plain.args,
            vec![OsString::from("--init-file"), file.clone().into()]
        );
        assert_eq!(plain.env, vec![("VR_IDE_INJECTION".into(), "1".into())]);
        assert_eq!(fs::read_to_string(&file).unwrap(), BASH);
        for args in [&["-l"][..], &["--login"], &["-i", "-l"], &["-L"]] {
            let login = inject(dir.path(), Path::new("bash"), &os(args), &[], none).unwrap();
            assert!(
                login
                    .env
                    .contains(&("VR_IDE_SHELL_LOGIN".into(), "1".into())),
                "{args:?}"
            );
        }
    }

    #[test]
    fn zsh_gets_interactive_flags_and_its_own_zdotdir_pointing_back_at_the_users() {
        let dir = tempfile::tempdir().unwrap();
        let home = |k: &str| (k == "HOME").then(|| OsString::from("/home/u"));
        let i = inject(dir.path(), Path::new("/usr/bin/zsh"), &[], &[], home).unwrap();
        assert_eq!(i.args, os(&["-i"]));
        let zdir = dir.path().join(ZSH_DIR);
        assert!(i.env.contains(&("ZDOTDIR".into(), zdir.clone().into())));
        assert!(
            i.env
                .contains(&("VR_IDE_USER_ZDOTDIR".into(), "/home/u".into()))
        );
        for f in [".zshenv", ".zprofile", ".zshrc", ".zlogin"] {
            assert!(zdir.join(f).is_file(), "{f}");
        }
        let login = inject(dir.path(), Path::new("zsh"), &os(&["--login"]), &[], home).unwrap();
        assert_eq!(login.args, os(&["-il"]));
        // The user's own ZDOTDIR (the caller's first, then the inherited one) wins over HOME.
        let env = [(OsString::from("ZDOTDIR"), OsString::from("/cfg/zsh"))];
        let own = inject(dir.path(), Path::new("zsh"), &[], &env, home).unwrap();
        assert!(
            own.env
                .contains(&("VR_IDE_USER_ZDOTDIR".into(), "/cfg/zsh".into()))
        );
    }

    #[test]
    fn other_shells_and_other_arguments_start_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        for shell in [
            "/bin/sh",
            "/usr/bin/fish",
            "dash",
            "/bin/bash5",
            "/opt/zsh/bin/zsh-5",
        ] {
            assert_eq!(
                inject(dir.path(), Path::new(shell), &[], &[], none),
                None,
                "{shell}"
            );
        }
        for args in [
            &["-c", "ls"][..],
            &["--norc"],
            &["script.sh"],
            &["-l", "-c", "x"],
        ] {
            assert_eq!(
                inject(dir.path(), Path::new("/bin/bash"), &os(args), &[], none),
                None,
                "{args:?}"
            );
        }
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            0,
            "nothing written"
        );
    }

    #[test]
    fn scripts_are_rewritten_only_when_they_differ_and_a_failed_write_starts_plain() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(BASH_FILE);
        inject(dir.path(), Path::new("bash"), &[], &[], none).unwrap();
        fs::write(&file, "stale").unwrap();
        inject(dir.path(), Path::new("bash"), &[], &[], none).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), BASH);
        let before = fs::metadata(&file).unwrap().modified().unwrap();
        inject(dir.path(), Path::new("bash"), &[], &[], none).unwrap();
        assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), before);
        // No temp file is left behind.
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names, vec![OsString::from(BASH_FILE)]);
        // A folder that cannot be made (a file in its place): the shell starts plain.
        let blocked = dir.path().join("blocked");
        fs::write(&blocked, "").unwrap();
        assert_eq!(inject(&blocked, Path::new("bash"), &[], &[], none), None);
    }

    #[test]
    fn the_folder_is_private() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("shell-integration");
        inject(&sub, Path::new("bash"), &[], &[], none).unwrap();
        assert_eq!(
            fs::metadata(&sub).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let f = fs::metadata(sub.join(BASH_FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(f & 0o777, 0o600);
    }
}
