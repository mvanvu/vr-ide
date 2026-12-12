//! SEC-S1..S5, S10, S11 at the unit level: the target validator, the argv, the fixed
//! LocalCommand, the bounded `ssh -G` probe, the recent file and the config parser. Nothing here
//! connects anywhere: `ssh -G` only prints a configuration, and the probe tests run shims.

use std::ffi::OsString;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;

fn t(s: &str) -> Target {
    Target::parse(s).unwrap_or_else(|| panic!("{s:?} should be a target"))
}

fn l(s: &str) -> args::Line {
    args::Line::parse(s, None).unwrap_or_else(|e| panic!("{s:?}: {e:?}"))
}

/// The probe of line `s`, run in `/` with the test's own `PATH` cleaned as a session's is.
fn pr(ssh: &Path, s: &str, timeout: Duration) -> Probe {
    let path = child_path(&std::env::var_os("PATH").unwrap_or_default());
    probe(ssh, &l(s), Path::new("/"), &path, &[], timeout)
}

fn strs(v: &[OsString]) -> Vec<String> {
    v.iter().map(|s| s.to_string_lossy().into_owned()).collect()
}

/// An executable script in `dir`.
fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let p = dir.join(name);
    crate::ssh_tests::write_executable(&p, &format!("#!/bin/sh\n{body}\n"));
    p
}

// ---- SEC-S1 ---------------------------------------------------------------------------------

#[test]
fn sec_s1_refused_targets() {
    let long_host = "a".repeat(254);
    let long_user = format!("{}@h", "u".repeat(65));
    let refused = [
        "",
        " ",
        "-oProxyCommand=x",
        "-F/tmp/c",
        "a -p 1",
        "a\tb",
        "a\x1b[2Jb",
        "a\nb",
        "a\u{7f}",
        "a\u{85}b",
        "%h",
        "a%d",
        "a$HOME",
        "${HOME}",
        "u@-x",
        "-u@h",
        "u@h@h",
        "@h",
        "u@",
        "h:0",
        "h:65536",
        "h:+22",
        "h:-1",
        "h:",
        "h:22x",
        "h:000022",
        "\u{202e}h",
        "hé",
        "h/x",
        "h\\x",
        "h'x",
        "h\"x",
        "h`x`",
        "h;x",
        "h x",
        ".h",
        "_h",
        "::1",
        "[::1",
        "[]",
        "[h]",
        "[::1]x",
        "[::1%eth0]:22",
        "[::1]:0",
        "u@[::1]:99999",
        "h:22:22",
        long_host.as_str(),
        long_user.as_str(),
    ];
    for s in refused {
        assert!(Target::parse(s).is_none(), "{s:?} must be refused");
    }
}

#[test]
fn sec_s1_accepted_targets_and_their_text() {
    for s in [
        "h",
        "bob@h:2222",
        "[::1]:22",
        "u@[fe80::1]:2200",
        "[::1]",
        "web-1.example.com",
        "my_host",
        "10.0.0.5:22",
        "_svc.x@h",
        "h:65535",
        "h:1",
    ] {
        assert_eq!(t(s).as_str(), s);
    }
    assert!(t("web1").is_alias());
    assert!(!t("bob@web1").is_alias() && !t("web1:22").is_alias() && !t("[::1]").is_alias());
}

// ---- SEC-S2, SEC-S5 -------------------------------------------------------------------------

#[test]
fn sec_s2_argv_for_each_target_shape() {
    let lc = "printf 'x'";
    assert_eq!(strs(&argv(&l("h"), None)), ["-o", "ControlMaster=no", "h"]);
    assert_eq!(
        strs(&argv(&l("bob@h:2222"), Some(lc))),
        [
            "-o",
            "ControlMaster=no",
            "-o",
            "PermitLocalCommand=yes",
            "-o",
            "LocalCommand=printf 'x'",
            "-p",
            "2222",
            "bob@h"
        ]
    );
    // The old address form goes without its brackets.
    assert_eq!(
        strs(&argv(&l("u@[::1]:22"), None)),
        ["-o", "ControlMaster=no", "-p", "22", "u@::1"]
    );
    assert_eq!(
        strs(&probe_argv(&l("bob@h:2222"))),
        ["-G", "-p", "2222", "bob@h"]
    );
    assert_eq!(strs(&probe_argv(&l("h"))), ["-G", "h"]);
}

/// SEC-3: the user's words come last and unchanged; with words that set what vr-ide's prefix
/// sets, the prefix is left out whole.
#[test]
fn sec_3_argv_keeps_the_user_s_words_and_drops_the_prefix_for_their_own_options() {
    let lc = "printf 'x'";
    assert_eq!(
        strs(&argv(&l("-i 'a b' -o ProxyCommand=x h ls -la"), Some(lc))),
        [
            "-o",
            "ControlMaster=no",
            "-o",
            "PermitLocalCommand=yes",
            "-o",
            "LocalCommand=printf 'x'",
            "-i",
            "a b",
            "-o",
            "ProxyCommand=x",
            "h",
            "ls",
            "-la"
        ]
    );
    for line in [
        "-o LocalCommand=x h",
        "-oPermitLocalCommand=no h",
        "-M h",
        "-o controlpath=/tmp/s h",
    ] {
        let words: Vec<String> = l(line).words().to_vec();
        assert_eq!(strs(&argv(&l(line), Some(lc))), words, "{line}");
        assert_eq!(strs(&argv(&l(line), None)), words, "{line}");
    }
    assert_eq!(
        strs(&probe_argv(&l("-F cfg -o User=x h"))),
        ["-G", "-F", "cfg", "-o", "User=x", "h"]
    );
}

#[test]
fn sec_4_the_child_path_has_no_empty_or_relative_entries() {
    assert_eq!(
        child_path(".:/shim::rel:/usr/bin:".as_ref()),
        "/shim:/usr/bin"
    );
    assert_eq!(child_path("".as_ref()), "");
    assert_eq!(child_path("./x:..".as_ref()), "");
}

/// vr-ide passes nothing that weakens or changes the user's ssh settings, and builds no shell
/// command line (the words are assembled here so this file does not match itself).
#[test]
fn sec_s2_the_ssh_code_names_no_shell_and_no_weakening_option() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let files = [
        dir.join("ssh/mod.rs"),
        dir.join("ssh/args.rs"),
        dir.join("ssh/config.rs"),
        dir.join("ssh/recent.rs"),
        dir.join("commands/ssh.rs"),
    ];
    let banned = [
        format!("\"{}\"", "sh"),
        format!("\"-{}\"", "c"),
        ["Strict", "HostKeyChecking"].concat(),
        ["UserKnown", "HostsFile"].concat(),
        ["Batch", "Mode"].concat(),
        format!("\"-{}\"", "F"),
        format!("\"-{}\"", "i"),
    ];
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        for b in &banned {
            assert!(!text.contains(b.as_str()), "{} holds {b}", f.display());
        }
    }
}

#[test]
fn sec_s2_ssh_is_found_on_absolute_path_entries_only() {
    let d = tempfile::tempdir().unwrap();
    let abs = d.path().join("bin");
    std::fs::create_dir(&abs).unwrap();
    let shim = script(&abs, "ssh", "exit 0");
    // Not executable, a directory: skipped.
    let other = d.path().join("other");
    std::fs::create_dir_all(other.join("ssh")).unwrap();
    let noexec = d.path().join("noexec");
    std::fs::create_dir(&noexec).unwrap();
    std::fs::write(noexec.join("ssh"), "x").unwrap();
    let path = format!(
        ".::rel:{}:{}:{}",
        other.display(),
        noexec.display(),
        abs.display()
    );
    assert_eq!(find_in_path(path.as_ref(), "ssh"), Some(shim));
    assert_eq!(find_in_path(".::rel".as_ref(), "ssh"), None);
    assert_eq!(find_in_path("".as_ref(), "ssh"), None);
}

// ---- SEC-S3 ---------------------------------------------------------------------------------

fn nonce_of(lc: &str) -> &str {
    &lc["printf '\\033]7717;vr-ide-ssh;".len()..lc.len() - "\\007'".len()]
}

fn is_local_command(lc: &str) -> bool {
    let Some(rest) = lc.strip_prefix("printf '\\033]7717;vr-ide-ssh;") else {
        return false;
    };
    let Some(nonce) = rest.strip_suffix("\\007'") else {
        return false;
    };
    nonce.len() == 32
        && nonce
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[test]
fn sec_s3_ten_thousand_local_commands_are_fixed_apart_from_a_unique_hex_nonce() {
    let mut seen = std::collections::HashSet::new();
    for _ in 0..10_000 {
        let n = Nonce::new().expect("the OS random source");
        let lc = n.local_command();
        assert!(is_local_command(&lc), "{lc}");
        for bad in ['%', '$', '`', '"', '\n'] {
            assert!(!lc.contains(bad), "{lc}");
        }
        let nonce = nonce_of(&lc).to_string();
        assert_eq!(
            n.marker(),
            format!("\x1b]7717;vr-ide-ssh;{nonce}\x07").into_bytes()
        );
        assert!(seen.insert(nonce), "a nonce came twice");
    }
}

#[test]
fn sec_s3_shells_print_exactly_the_marker() {
    let n = Nonce::new().unwrap();
    let mut ran = 0;
    for shell in ["sh", "bash", "dash", "zsh", "fish"] {
        let Some(exe) = find_in_path(std::env::var_os("PATH").unwrap().as_ref(), shell) else {
            continue;
        };
        let out = std::process::Command::new(exe)
            .arg(["-", "c"].concat())
            .arg(n.local_command())
            .output()
            .unwrap();
        assert_eq!(out.stdout, n.marker(), "{shell}");
        ran += 1;
    }
    assert!(ran >= 2, "sh and at least one more shell are installed");
}

/// The real `ssh -G` (prints the configuration, connects nowhere) keeps the value unchanged.
#[test]
fn sec_s3_ssh_echoes_the_local_command_unchanged() {
    let Some(ssh) = find_in_path(std::env::var_os("PATH").unwrap().as_ref(), "ssh") else {
        eprintln!("not-run: no ssh installed");
        return;
    };
    let n = Nonce::new().unwrap();
    let out = std::process::Command::new(ssh)
        .arg("-G")
        .arg(["-", "F"].concat())
        .arg("/dev/null")
        .args(argv(&l("h"), Some(&n.local_command())))
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.lines()
            .any(|l| l == format!("localcommand {}", n.local_command())),
        "{text}"
    );
    assert!(
        text.lines().any(|l| l == "permitlocalcommand yes"),
        "{text}"
    );
    assert!(text.lines().any(|l| l == "controlmaster false"), "{text}");
}

#[test]
fn sec_s7_the_nonce_does_not_show_in_debug_output() {
    let n = Nonce::new().unwrap();
    let lc = n.local_command();
    let shown = format!("{n:?}");
    assert!(!shown.contains(nonce_of(&lc)), "{shown}");
}

// ---- SEC-S4 ---------------------------------------------------------------------------------

/// A HOME whose ssh config is `config`, and a shim that runs the real ssh with it.
fn real_ssh_with_config(config: &str) -> Option<(tempfile::TempDir, PathBuf)> {
    let real = find_in_path(std::env::var_os("PATH")?.as_ref(), "ssh")?;
    let d = tempfile::tempdir().unwrap();
    let cfg = d.path().join("config");
    std::fs::write(&cfg, config).unwrap();
    let shim = script(
        d.path(),
        "ssh",
        &format!("exec {} -{} {} \"$@\"", real.display(), 'F', cfg.display()),
    );
    Some((d, shim))
}

const PROBE_WAIT: Duration = Duration::from_secs(5);

#[test]
fn sec_s4_real_ssh_g_output_is_parsed() {
    let Some((d, ssh)) = real_ssh_with_config(
        "Host plain\n  HostName 127.0.0.1\nHost mine\n  PermitLocalCommand no\n  LocalCommand touch /tmp/never\n",
    ) else {
        eprintln!("not-run: no ssh installed");
        return;
    };
    assert_eq!(
        pr(&ssh, "plain", PROBE_WAIT),
        Probe::Clean { shared: false }
    );
    assert_eq!(
        pr(&ssh, "bob@plain:2222", PROBE_WAIT),
        Probe::Clean { shared: false }
    );
    assert_eq!(pr(&ssh, "mine", PROBE_WAIT), Probe::UserLocalCommand);
    // An existing control socket: the session may ride on a shared connection.
    let sock = d.path().join("cm.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    std::fs::write(
        d.path().join("config"),
        format!("Host shared\n  ControlPath {}\n", sock.display()),
    )
    .unwrap();
    assert_eq!(
        pr(&ssh, "shared", PROBE_WAIT),
        Probe::Clean { shared: true }
    );
    assert_eq!(
        pr(&ssh, "plain", PROBE_WAIT),
        Probe::Clean { shared: false }
    );
}

#[test]
fn sec_s4_a_failing_probe_is_failed() {
    let d = tempfile::tempdir().unwrap();
    let ssh = script(d.path(), "ssh", "echo 'localcommand x'; exit 3");
    assert_eq!(pr(&ssh, "h", PROBE_WAIT), Probe::Failed);
    assert_eq!(
        pr(&d.path().join("missing"), "h", PROBE_WAIT),
        Probe::Failed
    );
}

#[test]
fn sec_s4_the_probe_gets_no_stdin_no_terminal_and_only_the_probe_argv() {
    let d = tempfile::tempdir().unwrap();
    let log = d.path().join("log");
    let ssh = script(
        d.path(),
        "ssh",
        &format!(
            "{{ echo \"argv:$*\"; if read x; then echo stdin:open; else echo stdin:eof; fi; \
             if (: </dev/tty) 2>/dev/null; then echo tty:yes; else echo tty:no; fi; \
             echo \"sid:$(ps -o sid= -p $$ | tr -d ' ') pid:$$\"; }} > {}",
            log.display()
        ),
    );
    assert_eq!(
        pr(&ssh, "bob@h:2222", PROBE_WAIT),
        Probe::Clean { shared: false }
    );
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("argv:-G -p 2222 bob@h\n"), "{text}");
    assert!(text.contains("stdin:eof"), "{text}");
    assert!(text.contains("tty:no"), "{text}");
    let ids = text.lines().find(|l| l.starts_with("sid:")).unwrap();
    let (sid, pid) = ids[4..].split_once(" pid:").unwrap();
    assert_eq!(sid, pid, "the probe leads its own session: {ids}");
}

/// Processes whose command line holds `needle` (/proc scan).
fn procs_with(needle: &str) -> Vec<u32> {
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().parse::<u32>().ok())
        .filter(|pid| {
            std::fs::read(format!("/proc/{pid}/cmdline"))
                .is_ok_and(|c| String::from_utf8_lossy(&c).contains(needle))
        })
        .collect()
}

#[test]
fn sec_s4_a_hanging_probe_is_killed_with_its_group_at_the_timeout() {
    let d = tempfile::tempdir().unwrap();
    // A helper of the probe (as `Match exec` would start) that outlives a plain kill of ssh.
    let ssh = script(
        d.path(),
        "ssh",
        "sleep 301 &\nsleep 302\necho 'localcommand late'",
    );
    let tag = d.path().file_name().unwrap().to_string_lossy().into_owned();
    let t0 = Instant::now();
    assert_eq!(pr(&ssh, "h", Duration::from_millis(400)), Probe::Failed);
    let took = t0.elapsed();
    assert!(
        took >= Duration::from_millis(400) && took < Duration::from_secs(3),
        "{took:?}"
    );
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let left = procs_with(&tag);
        if left.is_empty() {
            break;
        }
        assert!(Instant::now() < deadline, "left running: {left:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(PROBE_TIMEOUT, Duration::from_secs(5));
}

#[test]
fn sec_s4_probe_output_over_the_cap_is_failed() {
    let d = tempfile::tempdir().unwrap();
    let ssh = script(
        d.path(),
        "ssh",
        "head -c 400000 /dev/zero | tr '\\0' 'a'; echo; sleep 303",
    );
    let t0 = Instant::now();
    assert_eq!(pr(&ssh, "h", PROBE_WAIT), Probe::Failed);
    assert!(t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
    assert_eq!(PROBE_OUTPUT_CAP, 256 * 1024);
}

// ---- SEC-S10 --------------------------------------------------------------------------------

#[test]
fn sec_s10_sec_5_recent_file_is_private_bounded_and_most_recent_first() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("state/vr-ide");
    let file = dir.join("ssh-recent");
    let a = |text: &str| recent::Entry::new(text, Some(PathBuf::from("/w/a"))).unwrap();
    // A permissive umask must not widen the modes.
    let old = rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o022));
    let listed = recent::record(&file, &a("-i credentials/k bob@h")).unwrap();
    rustix::process::umask(old);
    assert_eq!(listed, [a("-i credentials/k bob@h")]);
    assert_eq!(std::fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
    recent::record(&file, &a("web1")).unwrap();
    recent::record(&file, &a("-i credentials/k bob@h")).unwrap();
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "/w/a\t-i credentials/k bob@h\n/w/a\tweb1\n"
    );
    for i in 0..30 {
        recent::record(&file, &a(&format!("host{i}"))).unwrap();
    }
    let all = recent::load(&file);
    assert_eq!(all.len(), recent::MAX);
    assert_eq!(all[0], a("host29"));
    assert_eq!(std::fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
    // Long lines: the oldest entries go so the file stays loadable.
    for i in 0..20 {
        let long = format!("-o User={} h{i}", "u".repeat(4000));
        recent::record(&file, &a(&long)).unwrap();
    }
    assert!(std::fs::metadata(&file).unwrap().len() <= 64 * 1024);
    let all = recent::load(&file);
    assert!(!all.is_empty() && all[0].text.ends_with(" h19"));
    // No temp file is left beside it; the lock file stays, private as well.
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["ssh-recent", "ssh-recent.lock"]);
    let lock = std::fs::metadata(dir.join("ssh-recent.lock")).unwrap();
    assert_eq!(lock.mode() & 0o777, 0o600);
    // A folder that cannot be written on one line is not recorded.
    let odd = recent::Entry::new("web9", Some(PathBuf::from("/w/a\tb"))).unwrap();
    let before = std::fs::read_to_string(&file).unwrap();
    recent::record(&file, &odd).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
}

#[test]
fn sec_s10_sec_5_loading_revalidates_every_line_and_migrates_old_targets() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("ssh-recent");
    let write = |text: &str| {
        let _ = std::fs::remove_file(&file);
        let mut f = crate::recovery::create_private_file(&file).unwrap();
        std::io::Write::write_all(&mut f, text.as_bytes()).unwrap();
    };
    write(
        "-oProxyCommand=x\na b\nok1\n\nu@h@h\nok1\nbob@ok2:2222\n%h\n\
         /w/a\t-i 'k 1' ok3\nrel\t-i k ok4\n/w/b\t\"unclosed ok5\n/w/b\t-- -oX=y\n\t-p 22 ok6\n",
    );
    let got: Vec<(String, Option<PathBuf>)> = recent::load(&file)
        .into_iter()
        .map(|e| (e.text, e.base))
        .collect();
    assert_eq!(
        got,
        [
            ("ok1".to_string(), None),
            ("-p 2222 bob@ok2".to_string(), None),
            ("-i 'k 1' ok3".to_string(), Some(PathBuf::from("/w/a"))),
            ("-p 22 ok6".to_string(), None),
        ]
    );
    // An old entry recorded again keeps having no folder, and stays loadable.
    let first = recent::load(&file).remove(1);
    recent::record(&file, &first).unwrap();
    assert_eq!(recent::load(&file)[0], first);
    let many: String = (0..10_000).map(|i| format!("host{i}\n")).collect();
    assert!(many.len() > 64 * 1024);
    write(&many);
    assert!(recent::load(&file).is_empty(), "over 64 KiB is ignored");
    let fits: String = (0..5_000).map(|i| format!("h{i}\n")).collect();
    assert!(fits.len() <= 64 * 1024);
    write(&fits);
    assert_eq!(recent::load(&file).len(), recent::MAX);
    assert!(recent::load(&d.path().join("missing")).is_empty());
    assert!(recent::load(d.path()).is_empty(), "a directory is no list");
}

#[test]
fn sec_5_a_file_others_can_write_is_ignored() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("ssh-recent");
    std::fs::write(&file, "web1\n").unwrap();
    for (mode, listed) in [(0o600, 1), (0o644, 1), (0o666, 0), (0o620, 0), (0o602, 0)] {
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        assert_eq!(recent::load(&file).len(), listed, "{mode:o}");
    }
}

#[test]
fn sec_s10_a_symlink_at_the_path_is_replaced_not_followed() {
    let d = tempfile::tempdir().unwrap();
    let victim = d.path().join("victim");
    std::fs::write(&victim, "keep me\n").unwrap();
    let file = d.path().join("ssh-recent");
    symlink(&victim, &file).unwrap();
    assert!(recent::load(&file).is_empty(), "a link is not read");
    let e = recent::Entry::new("web1", Some(PathBuf::from("/w"))).unwrap();
    recent::record(&file, &e).unwrap();
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep me\n");
    let meta = std::fs::symlink_metadata(&file).unwrap();
    assert!(meta.file_type().is_file());
    assert_eq!(meta.mode() & 0o777, 0o600);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "/w\tweb1\n");
}

// ---- FU-RLOCK: one change of a recent list at a time, across windows ------------------------
// `flock` locks belong to an open file, so two threads that each open the lock file contend as
// two windows do.

/// The lock of the list at `file`, taken as another window would and held until dropped.
fn hold_list_lock(file: &Path) -> std::fs::File {
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(recent::lock_path(file).unwrap())
        .unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    lock
}

/// Whether nobody holds the lock of the list at `file` within 2 s. A child another test forks
/// while a change holds the lock keeps a copy of its descriptor until its exec closes it (it is
/// close-on-exec), so a lock let go here can stay held for a moment in the full parallel run;
/// a lock this process leaks, or one a child's program keeps, stays held past the wait.
fn list_lock_free(file: &Path) -> bool {
    let lock = std::fs::File::open(recent::lock_path(file).unwrap()).unwrap();
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        if rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).is_ok() {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The names in `dir`, sorted.
fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Runs the change `f` until it is not refused as busy. The racing writers below loop with no
/// pause, which a window never does: one of them can be kept from the lock for longer than
/// [`recent::LOCK_WAIT`] on a slow disk, and its change is then refused (the tested behaviour
/// of a stuck holder), not lost. Any other error fails the test.
fn until_not_busy<T>(f: impl Fn() -> std::io::Result<T>) -> T {
    for _ in 0..20 {
        match f() {
            Ok(v) => return v,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => panic!("{e}"),
        }
    }
    panic!("the list stayed busy");
}

#[test]
fn rlock_two_windows_recording_at_once_both_keep_their_ssh_lines() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(recent::FILE);
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|s| {
        for who in ["a", "b"] {
            let (file, start) = (&file, &start);
            s.spawn(move || {
                start.wait();
                for i in 0..recent::MAX / 2 {
                    let e = recent::Entry::new(&format!("{who}{i}"), Some(PathBuf::from("/w")));
                    let e = e.unwrap();
                    until_not_busy(|| recent::record(file, &e));
                }
            });
        }
    });
    let mut got: Vec<String> = recent::load(&file).into_iter().map(|e| e.text).collect();
    got.sort();
    let mut want: Vec<String> = (0..recent::MAX / 2)
        .flat_map(|i| [format!("a{i}"), format!("b{i}")])
        .collect();
    want.sort();
    assert_eq!(got, want, "no write of one window is lost to the other's");
    assert_eq!(names_in(d.path()), ["ssh-recent", "ssh-recent.lock"]);
    assert!(
        list_lock_free(&file),
        "the lock is released after each change"
    );
}

#[test]
fn rlock_two_windows_recording_at_once_both_keep_their_remote_workspaces() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(remote_recent::FILE);
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|s| {
        for who in ["a", "b"] {
            let (file, start) = (&file, &start);
            s.spawn(move || {
                start.wait();
                for i in 0..remote_recent::MAX / 2 {
                    let e = remote_recent::Entry::new(
                        &format!("{who}{i}.example.com"),
                        vec![PathBuf::from("/srv/project-a")],
                    );
                    let e = e.unwrap();
                    until_not_busy(|| remote_recent::record(file, &e));
                }
            });
        }
    });
    let mut got: Vec<String> = remote_recent::load(&file)
        .into_iter()
        .map(|e| e.host)
        .collect();
    got.sort();
    let mut want: Vec<String> = (0..remote_recent::MAX / 2)
        .flat_map(|i| [format!("a{i}.example.com"), format!("b{i}.example.com")])
        .collect();
    want.sort();
    assert_eq!(got, want, "no write of one window is lost to the other's");
    assert_eq!(names_in(d.path()), ["remote-recent", "remote-recent.lock"]);
    assert!(list_lock_free(&file));
}

#[test]
fn rlock_forget_under_contention_removes_only_its_target() {
    let d = tempfile::tempdir().unwrap();
    let gone = t("bob@gone.example.com");
    let plain = d.path().join(recent::FILE);
    let remote = d.path().join(remote_recent::FILE);
    let line = |s: &str| recent::Entry::new(s, Some(PathBuf::from("/w"))).unwrap();
    let ws = |h: &str| remote_recent::Entry::new(h, vec![PathBuf::from("/srv/p")]).unwrap();
    for s in [
        "bob@gone.example.com",
        "keep.example.com",
        "-p 22 bob@gone.example.com",
    ] {
        recent::record(&plain, &line(s)).unwrap();
    }
    for h in [
        "bob@gone.example.com",
        "keep.example.com",
        "ssh://bob@gone.example.com",
    ] {
        remote_recent::record(&remote, &ws(h)).unwrap();
    }
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|s| {
        s.spawn(|| {
            start.wait();
            for i in 0..8 {
                until_not_busy(|| recent::record(&plain, &line(&format!("other{i}.example.com"))));
                until_not_busy(|| {
                    remote_recent::record(&remote, &ws(&format!("other{i}.example.com")))
                });
            }
        });
        s.spawn(|| {
            start.wait();
            // Forget runs the two lists one after the other, as `/remote forget` does.
            until_not_busy(|| recent::remove_target(&plain, &gone));
            until_not_busy(|| remote_recent::remove_target(&remote, &gone));
        });
    });
    let mut lines: Vec<String> = recent::load(&plain).into_iter().map(|e| e.text).collect();
    lines.sort();
    let mut hosts: Vec<String> = remote_recent::load(&remote)
        .into_iter()
        .map(|e| e.host)
        .collect();
    hosts.sort();
    let mut want: Vec<String> = (0..8).map(|i| format!("other{i}.example.com")).collect();
    want.push("keep.example.com".to_string());
    want.sort();
    assert_eq!(
        lines, want,
        "only the target's lines went, every other line stayed"
    );
    assert_eq!(hosts, want, "only the target's workspaces went");
}

#[test]
fn rlock_a_change_reads_the_list_only_once_it_holds_the_lock() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(recent::FILE);
    // A stale temp of a window that died before its rename.
    std::fs::write(d.path().join(".ssh-recent.tmp"), "half").unwrap();
    let held = hold_list_lock(&file);
    let mine = recent::Entry::new("mine.example.com", Some(PathBuf::from("/w"))).unwrap();
    std::thread::scope(|s| {
        let waiting = s.spawn(|| recent::record(&file, &mine));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!waiting.is_finished(), "the change waits for the holder");
        // The other window writes its change while it holds the lock, then lets go.
        recent::write_records(&file, &["/w\ttheirs.example.com".to_string()]).unwrap();
        drop(held);
        let got: Vec<String> = waiting
            .join()
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|e| e.text)
            .collect();
        assert_eq!(got, ["mine.example.com", "theirs.example.com"]);
    });
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "/w\tmine.example.com\n/w\ttheirs.example.com\n"
    );
    assert_eq!(names_in(d.path()), ["ssh-recent", "ssh-recent.lock"]);
    // The same for the remote list.
    let remote = d.path().join(remote_recent::FILE);
    let held = hold_list_lock(&remote);
    let e = remote_recent::Entry::new("mine.example.com", vec![PathBuf::from("/srv/p")]).unwrap();
    std::thread::scope(|s| {
        let waiting = s.spawn(|| remote_recent::record(&remote, &e));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!waiting.is_finished());
        recent::write_records(&remote, &["theirs.example.com\t/srv/q".to_string()]).unwrap();
        drop(held);
        let got: Vec<String> = waiting
            .join()
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|e| e.host)
            .collect();
        assert_eq!(got, ["mine.example.com", "theirs.example.com"]);
    });
}

#[test]
fn rlock_a_stuck_holder_fails_the_change_in_time_and_nothing_is_written() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(recent::FILE);
    recent::write_records(&file, &["/w\tweb1".to_string()]).unwrap();
    let held = hold_list_lock(&file);
    let started = Instant::now();
    let mut ran = false;
    let err = recent::with_lock(&file, Duration::from_millis(50), || {
        ran = true;
        Ok(())
    })
    .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock);
    assert!(!ran, "nothing runs without the lock");
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(
        recent::LOCK_WAIT <= Duration::from_secs(2),
        "a window never waits long"
    );
    // The public change gives up the same way, within its wait, and leaves the file alone.
    let started = Instant::now();
    let e = recent::Entry::new("web2", Some(PathBuf::from("/w"))).unwrap();
    assert!(recent::record(&file, &e).is_err());
    assert!(started.elapsed() < recent::LOCK_WAIT + Duration::from_secs(1));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "/w\tweb1\n");
    drop(held);
    recent::record(&file, &e).unwrap();
    assert_eq!(recent::load(&file).len(), 2);
}

#[test]
fn rlock_the_lock_is_let_go_on_return_on_error_and_on_panic() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(recent::FILE);
    recent::with_lock(&file, Duration::from_millis(50), || Ok(())).unwrap();
    assert!(list_lock_free(&file));
    let err = recent::with_lock(&file, Duration::from_millis(50), || {
        Err::<(), _>(std::io::Error::other("failed halfway"))
    });
    assert!(err.is_err());
    assert!(list_lock_free(&file));
    let panicked = std::panic::catch_unwind(|| {
        let _ = recent::with_lock(
            &file,
            Duration::from_millis(50),
            || -> std::io::Result<()> { panic!("a bug while holding the lock") },
        );
    });
    assert!(panicked.is_err());
    assert!(list_lock_free(&file), "a panic does not keep the lock");
}

/// A child another thread forks while a change holds the lock (a terminal, a tool) keeps a
/// copy of the lock's descriptor until it execs: the lock is free once it has, while the
/// program it runs goes on (the descriptor is close-on-exec, so the program never holds it).
#[test]
fn rlock_a_child_forked_during_a_change_lets_the_lock_go_at_its_exec() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(recent::FILE);
    let mut child = None;
    recent::with_lock(&file, Duration::from_millis(50), || {
        child = Some(crate::session_tests::child_paused_before_exec_of(
            Duration::from_millis(300),
            &["/bin/sleep", "3"],
        ));
        Ok(())
    })
    .unwrap();
    assert!(
        list_lock_free(&file),
        "free once the child runs its program"
    );
    child.unwrap().join().unwrap();
}

#[test]
fn rlock_a_read_only_folder_fails_the_change_at_once() {
    use std::os::unix::fs::PermissionsExt;
    if rustix::process::geteuid().is_root() {
        return; // root writes into a read-only folder all the same
    }
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join(recent::FILE);
    recent::write_records(&file, &["/w\tweb1".to_string()]).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let started = Instant::now();
    let e = recent::Entry::new("web2", Some(PathBuf::from("/w"))).unwrap();
    let plain = recent::record(&file, &e);
    let ws = remote_recent::Entry::new("web2", vec![PathBuf::from("/srv/p")]).unwrap();
    let remote = remote_recent::record(&dir.join(remote_recent::FILE), &ws);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(plain.is_err() && remote.is_err());
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "no wait for a lock it cannot make"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "/w\tweb1\n");
    assert_eq!(names_in(&dir), ["ssh-recent"]);
}

#[test]
fn rlock_a_lock_file_that_is_a_link_or_not_a_file_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(recent::FILE);
    let victim = d.path().join("victim");
    std::fs::write(&victim, "keep me\n").unwrap();
    symlink(&victim, recent::lock_path(&file).unwrap()).unwrap();
    let e = recent::Entry::new("web1", Some(PathBuf::from("/w"))).unwrap();
    assert!(recent::record(&file, &e).is_err());
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep me\n");
    assert!(!file.exists());
    let remote = d.path().join(remote_recent::FILE);
    std::fs::create_dir(recent::lock_path(&remote).unwrap()).unwrap();
    let ws = remote_recent::Entry::new("web1", vec![PathBuf::from("/srv/p")]).unwrap();
    assert!(remote_recent::record(&remote, &ws).is_err());
    assert!(!remote.exists());
}

// ---- SEC-S11 --------------------------------------------------------------------------------

fn home_with(config: &str) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join(".ssh")).unwrap();
    std::fs::write(d.path().join(".ssh/config"), config).unwrap();
    d
}

#[test]
fn sec_s11_only_concrete_valid_host_tokens_are_listed() {
    let d = home_with(
        "# comment\nHost -oProxyCommand=x a*b !c \"d e\" ok\n  HostName 10.0.0.1\n\
         host=second third\n\tHOST fourth\nMatch host ok exec \"touch /tmp/never\"\n\
         Host fifth ? * u@h h:22 %h ok\nHostName notahost\nHostKeyAlias nope\n\
         Host prod # main server\nHost \"#quoted\" sixth #seventh\n",
    );
    // An unquoted token starting with `#` ends the line (OpenSSH 8.7+).
    assert_eq!(
        config::hosts(d.path()),
        ["ok", "second", "third", "fourth", "fifth", "prod", "sixth"]
    );
    assert!(config::hosts(&d.path().join("no-home")).is_empty());
}

#[test]
fn sec_s11_includes_are_followed_within_bounds() {
    let d = home_with("Include extra conf.d/*.conf ~/.ssh/tilde \"quoted name\"\nHost main\n");
    let ssh = d.path().join(".ssh");
    std::fs::write(
        ssh.join("extra"),
        "Host extra1\nInclude config\nInclude extra\n",
    )
    .unwrap();
    std::fs::create_dir(ssh.join("conf.d")).unwrap();
    std::fs::write(ssh.join("conf.d/b.conf"), "Host b1\n").unwrap();
    std::fs::write(ssh.join("conf.d/a.conf"), "Host a1\nInclude b.conf\n").unwrap();
    std::fs::write(ssh.join("conf.d/skip.txt"), "Host skipped\n").unwrap();
    std::fs::write(ssh.join("tilde"), "Host tilde1\n").unwrap();
    std::fs::write(ssh.join("quoted name"), "Host quoted1\n").unwrap();
    // Each file once (self-Include, A<->B loop), globs in name order, relative to ~/.ssh.
    assert_eq!(
        config::hosts(d.path()),
        ["extra1", "a1", "b1", "tilde1", "quoted1", "main"]
    );
}

#[test]
fn sec_s11_hostile_configs_neither_hang_nor_flood() {
    let d = home_with("");
    let ssh = d.path().join(".ssh");
    // A FIFO nobody writes to, a device, a directory, a huge file, a glob over `/`.
    rustix::fs::mknodat(
        rustix::fs::CWD,
        ssh.join("fifo"),
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .unwrap();
    std::fs::create_dir(ssh.join("dir")).unwrap();
    let big = std::fs::File::create(ssh.join("big")).unwrap();
    big.set_len(50 * 1024 * 1024).unwrap();
    let mut over = String::from("Host over-limit\n");
    over.push_str(&"#".repeat(1024 * 1024));
    std::fs::write(ssh.join("over"), over).unwrap();
    let many: String = (0..5_000).map(|i| format!("Host many{i}\n")).collect();
    std::fs::write(ssh.join("many"), many).unwrap();
    std::fs::write(
        ssh.join("config"),
        "Include /dev/zero fifo dir big over /* ${HOME}/x %d/y\nInclude config\nHost ok\nInclude many\n",
    )
    .unwrap();
    let t0 = Instant::now();
    let hosts = config::hosts(d.path());
    let took = t0.elapsed();
    // A read that waits on the FIFO or follows /dev/zero never ends; the bound only has to
    // tell that from the real work (5,000 lines and a 1 MiB cap), which a loaded machine
    // slows to well over a fixed 200 ms.
    assert!(took < HOSTILE_BOUND, "{took:?}");
    assert_eq!(hosts[0], "ok");
    assert_eq!(hosts.len(), config::MAX_ALIASES);
    // A config that is itself a FIFO.
    std::fs::remove_file(ssh.join("config")).unwrap();
    std::fs::rename(ssh.join("fifo"), ssh.join("config")).unwrap();
    let t0 = Instant::now();
    assert!(config::hosts(d.path()).is_empty());
    assert!(t0.elapsed() < HOSTILE_BOUND);
}

/// What a config read may take on a loaded machine; a hang never ends.
const HOSTILE_BOUND: Duration = Duration::from_secs(5);

#[test]
fn sec_s11_file_count_depth_and_glob_matches_are_capped() {
    // A chain deeper than the depth cap.
    let d = home_with("Include chain0\n");
    let ssh = d.path().join(".ssh");
    for i in 0..40 {
        std::fs::write(
            ssh.join(format!("chain{i}")),
            format!("Host c{i}\nInclude chain{}\n", i + 1),
        )
        .unwrap();
    }
    let hosts = config::hosts(d.path());
    assert_eq!(hosts.len(), config::MAX_DEPTH, "{hosts:?}");
    // More files than the file cap, through globs that each match more than the glob cap.
    let d = home_with("Include a/* b/*\n");
    let ssh = d.path().join(".ssh");
    for sub in ["a", "b"] {
        std::fs::create_dir(ssh.join(sub)).unwrap();
        for i in 0..300 {
            std::fs::write(
                ssh.join(format!("{sub}/f{i:03}")),
                format!("Host {sub}{i}\n"),
            )
            .unwrap();
        }
    }
    let hosts = config::hosts(d.path());
    // The main file counts as one of the files.
    assert_eq!(hosts.len(), config::MAX_FILES - 1, "{}", hosts.len());
    assert_eq!(
        (config::MAX_GLOB_MATCHES, config::MAX_FILE_BYTES),
        (256, 1024 * 1024)
    );
}

// ---- SEC-S7, SEC-S9 -------------------------------------------------------------------------

/// Nothing typed into or printed by a terminal can reach a log: the emulator crate logs
/// nothing at all, and the panel and the ssh code log only the one I/O error of the recent
/// file (vr-ide installs no log sink either).
#[test]
fn sec_s9_terminal_and_ssh_code_log_no_keys_bytes_or_nonce() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let logs = |file: &Path| {
        let text = std::fs::read_to_string(file).unwrap_or_else(|e| panic!("{file:?}: {e}"));
        text.lines()
            .filter(|l| {
                ["tracing::", "eprintln!", "println!", "dbg!"]
                    .iter()
                    .any(|m| l.contains(m))
            })
            .map(|l| l.trim().to_string())
            .collect::<Vec<_>>()
    };
    for entry in std::fs::read_dir(crates.join("vr-term/src"))
        .unwrap()
        .flatten()
    {
        if entry.path().extension().is_some_and(|e| e == "rs") {
            assert_eq!(logs(&entry.path()), Vec::<String>::new(), "{entry:?}");
        }
    }
    let src = crates.join("vr-ide/src");
    for f in [
        "commands/terminal.rs",
        "ssh/mod.rs",
        "ssh/args.rs",
        "ssh/config.rs",
        "ssh/recent.rs",
    ] {
        assert_eq!(logs(&src.join(f)), Vec::<String>::new(), "{f}");
    }
    assert_eq!(
        logs(&src.join("commands/ssh.rs")),
        ["Err(e) => tracing::debug!(error = %e, \"ssh recent list not written\"),"]
    );
}

#[test]
fn sec_s4_a_probe_that_closes_its_output_but_stays_is_killed_at_the_timeout() {
    let d = tempfile::tempdir().unwrap();
    let ssh = script(
        d.path(),
        "ssh",
        "echo 'permitlocalcommand no'\nexec >/dev/null\nsleep 304",
    );
    let tag = d.path().file_name().unwrap().to_string_lossy().into_owned();
    let t0 = Instant::now();
    assert_eq!(pr(&ssh, "h", Duration::from_millis(300)), Probe::Failed);
    assert!(t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
    let deadline = Instant::now() + Duration::from_secs(3);
    while !procs_with(&tag).is_empty() {
        assert!(Instant::now() < deadline, "left running");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Threads of this process whose name starts with `prefix`.
fn threads_named(prefix: &str) -> usize {
    std::fs::read_dir("/proc/self/task")
        .unwrap()
        .flatten()
        .filter(|e| {
            std::fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.starts_with(prefix))
        })
        .count()
}

/// A helper that leaves the probe's session (`setsid`, as a `Match exec` command could) and
/// keeps the output open: the probe still ends at its timeout, and no thread stays behind
/// waiting for that output to close.
#[test]
fn sec_s4_a_helper_outside_the_group_that_keeps_the_output_open_leaves_no_thread() {
    let d = tempfile::tempdir().unwrap();
    let helper_pid = |f: &Path| -> Option<rustix::process::Pid> {
        let raw: i32 = std::fs::read_to_string(f).ok()?.trim().parse().ok()?;
        rustix::process::Pid::from_raw(raw)
    };
    // The script prints and exits only once the helper is outside its group and holds the
    // output. A timeout that comes before that kills the helper's start with the group: such a
    // run proves nothing, so it runs again with twice the time.
    let mut timeout = Duration::from_millis(300);
    for run in 0.. {
        let dir = d.path().join(run.to_string());
        std::fs::create_dir(&dir).unwrap();
        let (pid_file, started) = (dir.join("helper.pid"), dir.join("started"));
        let ssh = script(
            &dir,
            "ssh",
            // The helper waits until this test ends (at most `FAKE_MAX_SECS`): a probe that
            // blocks on its output fails the bound below instead of hanging.
            &vr_core::testutil::tie_to_test(&format!(
                "setsid sh -c 'echo $$ > {p}.tmp; mv {p}.tmp {p}; @TEST_WAIT_MAX@' &\n\
                 while [ ! -s {p} ]; do sleep 0.01; done\n\
                 : > {s}\necho 'permitlocalcommand no'\nexit 0",
                p = pid_file.display(),
                s = started.display()
            )),
        );
        let t0 = Instant::now();
        assert_eq!(pr(&ssh, "h", timeout), Probe::Failed);
        // The helper holds the output open until it is killed below: the probe ending at all
        // proves it gave up at its timeout. The bound only leaves room for load.
        let took = t0.elapsed();
        assert!(took < timeout + Duration::from_secs(30), "{took:?}");
        let leaked = threads_named("vr-ssh-probe-r");
        // The helper is this test's own process and leads its own group: end all of it.
        let helper = helper_pid(&pid_file);
        if let Some(pid) = helper {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
        if started.exists() {
            assert!(helper.is_some(), "the helper wrote no pid");
            assert_eq!(leaked, 0);
            return;
        }
        assert!(
            timeout < Duration::from_secs(10),
            "the helper never got outside the group, last timeout {timeout:?}"
        );
        timeout *= 2;
    }
}

/// SEC-38: the `ssh -G` probe runs the user's `Match exec` commands, so it drops the variables
/// it is told to (a variable of the test run stands in for an inherited account variable).
#[test]
fn sec_38_the_probe_drops_the_variables_it_is_told_to() {
    let d = tempfile::tempdir().unwrap();
    let ssh = script(
        d.path(),
        "ssh",
        "if [ -n \"$CARGO_MANIFEST_DIR\" ]; then exit 3; fi; echo 'hostname h'",
    );
    let path = child_path(&std::env::var_os("PATH").unwrap_or_default());
    let run = |drop: &[OsString]| probe(&ssh, &l("h"), Path::new("/"), &path, drop, PROBE_WAIT);
    assert_eq!(run(&[]), Probe::Failed);
    assert_eq!(
        run(&[OsString::from("CARGO_MANIFEST_DIR")]),
        Probe::Clean { shared: false }
    );
}
