//! Helper download (R33): a fake curl stands in for the network in every test.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use vr_remote::builds::{CompiledBuild, ConnectError, cache_path};
use vr_remote::fetch::{self, FetchOptions};

#[path = "common/exec.rs"]
mod exec;

use exec::write_executable;

const X86: &str = "x86_64-unknown-linux-musl";
const URL: &str = "https://example.invalid/vr-server-x86_64-unknown-linux-musl";

struct Fx {
    _dir: tempfile::TempDir,
    root: PathBuf,
    bin: PathBuf,
    cache: PathBuf,
    build: CompiledBuild,
    bytes: Vec<u8>,
}

impl Fx {
    fn new(mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let bin = root.join("bin");
        fs::create_dir(&bin).unwrap();
        let curl = bin.join("curl");
        write_executable(
            &curl,
            &fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bin/fake-curl"))
                .unwrap(),
        );
        // 4 KiB that never starts with the byte the tampered mode writes.
        let bytes: Vec<u8> = (0..4096u32).map(|i| b'a' + (i % 26) as u8).collect();
        fs::write(bin.join("src"), &bytes).unwrap();
        fs::write(bin.join("mode"), mode).unwrap();
        let cache = root.join("cache");
        fs::create_dir(&cache).unwrap();
        fs::set_permissions(&cache, fs::Permissions::from_mode(0o700)).unwrap();
        let build = CompiledBuild {
            triple: X86,
            sha256: Sha256::digest(&bytes).into(),
            size: bytes.len() as u64,
        };
        Fx {
            _dir: dir,
            root,
            bin,
            cache,
            build,
            bytes,
        }
    }

    fn opts(&self) -> FetchOptions {
        FetchOptions {
            url: URL.into(),
            curl: fetch::find_curl(Some(self.bin.as_os_str())),
            max_time: Duration::from_secs(300),
        }
    }

    fn dest(&self) -> PathBuf {
        cache_path(&self.cache, &self.build)
    }

    fn run(&self, opts: &FetchOptions) -> Result<(), ConnectError> {
        let cancel = AtomicBool::new(false);
        fetch::fetch_with(opts, &self.build, &self.dest(), &|_, _| {}, &cancel)
    }

    fn argv(&self) -> Option<Vec<String>> {
        let text = fs::read_to_string(self.bin.join("argv")).ok()?;
        Some(text.lines().map(String::from).collect())
    }

    fn pid(&self) -> u32 {
        fs::read_to_string(self.bin.join("pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }

    /// Everything left in the triple folder: after a failure there must be no file at all.
    fn leftovers(&self) -> Vec<String> {
        let dir = self.dest().parent().unwrap().to_path_buf();
        match fs::read_dir(dir) {
            Ok(rd) => rd
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect(),
            Err(_) => vec![],
        }
    }
}

fn mode_of(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().mode() & 0o7777
}

fn gone(pid: u32) -> bool {
    !Path::new(&format!("/proc/{pid}")).exists()
}

#[test]
fn fetch_release_url_is_pinned_https_for_this_version() {
    assert_eq!(
        fetch::release_url(X86),
        format!(
            "https://github.com/mvanvu/vr-ide/releases/download/v{}/vr-server-{X86}",
            env!("CARGO_PKG_VERSION")
        )
    );
}

#[test]
fn fetch_curl_argv_is_the_pinned_list() {
    let argv = fetch::curl_argv(URL, 4096, 300);
    let want: Vec<OsString> = [
        "--disable",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--tlsv1.2",
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--max-redirs",
        "5",
        "--max-filesize",
        "4096",
        "--max-time",
        "300",
        "--output",
        "-",
        "--url",
        URL,
    ]
    .iter()
    .map(OsString::from)
    .collect();
    assert_eq!(argv, want);
    // `--disable` must come first or curl reads ~/.curlrc, which could turn the checks off.
    assert_eq!(argv[0], "--disable");
    let forbidden = [
        "-k",
        "--insecure",
        "-K",
        "--config",
        "--proto-default",
        "-x",
        "--proxy-insecure",
        "--doh-insecure",
        "-v",
        "--verbose",
        "--trace",
        "--trace-ascii",
        "-w",
        "--write-out",
    ];
    for word in &argv {
        let w = word.to_str().unwrap();
        assert!(!forbidden.contains(&w), "forbidden curl option {w}");
        assert!(!w.starts_with("http://"), "plain http in {w}");
    }
}

#[test]
fn fetch_find_curl_takes_only_absolute_path_entries() {
    let fx = Fx::new("good");
    let rel = Path::new("bin");
    // Relative entries are never searched, even when they hold a curl.
    let path = std::env::join_paths([rel.to_path_buf(), fx.bin.clone()]).unwrap();
    assert_eq!(fetch::find_curl(Some(&path)), Some(fx.bin.join("curl")));
    assert_eq!(
        fetch::find_curl(Some(OsString::from("bin").as_os_str())),
        None
    );
    assert_eq!(fetch::find_curl(Some(OsString::from("").as_os_str())), None);

    // A folder or a non-executable file named curl is skipped.
    let odd = fx.root.join("odd");
    fs::create_dir_all(odd.join("curl")).unwrap();
    let noexec = fx.root.join("noexec");
    fs::create_dir(&noexec).unwrap();
    fs::write(noexec.join("curl"), "#!/bin/sh\n").unwrap();
    fs::set_permissions(noexec.join("curl"), fs::Permissions::from_mode(0o644)).unwrap();
    let path = std::env::join_paths([odd, noexec, fx.bin.clone()]).unwrap();
    assert_eq!(fetch::find_curl(Some(&path)), Some(fx.bin.join("curl")));
}

#[test]
fn fetch_good_download_is_kept_0500_in_private_folders() {
    let fx = Fx::new("good");
    let seen = Mutex::new(Vec::new());
    let cancel = AtomicBool::new(false);
    fetch::fetch_with(
        &fx.opts(),
        &fx.build,
        &fx.dest(),
        &|got, total| seen.lock().unwrap().push((got, total)),
        &cancel,
    )
    .unwrap();

    let dest = fx.dest();
    assert_eq!(fs::read(&dest).unwrap(), fx.bytes);
    assert_eq!(mode_of(&dest), 0o500);
    let mut dir = dest.parent().unwrap();
    for _ in 0..4 {
        assert_eq!(mode_of(dir), 0o700, "{}", dir.display());
        dir = dir.parent().unwrap();
    }
    assert_eq!(fx.leftovers(), vec!["vr-server".to_string()]);

    let seen = seen.into_inner().unwrap();
    assert_eq!(seen.first(), Some(&(0, 4096)));
    assert_eq!(seen.last(), Some(&(4096, 4096)));

    // The argv curl got: the pinned list, with the body on stdout (no path to open).
    let argv = fx.argv().unwrap();
    let want = fetch::curl_argv(URL, 4096, 300);
    assert_eq!(
        argv,
        want.iter()
            .map(|a| a.to_str().unwrap().to_string())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        argv[argv.iter().position(|a| a == "--output").unwrap() + 1],
        "-"
    );
    let cwd = fs::read_to_string(fx.bin.join("cwd")).unwrap();
    assert_eq!(Path::new(cwd.trim()), dest.parent().unwrap());
}

#[test]
fn fetch_bad_bytes_are_never_kept() {
    for mode in ["truncated", "tampered", "oversized", "capped", "replace"] {
        let fx = Fx::new(mode);
        assert_eq!(
            fx.run(&fx.opts()),
            Err(ConnectError::DownloadMismatch),
            "{mode}"
        );
        assert!(!fx.dest().exists(), "{mode}: kept");
        assert!(fx.leftovers().is_empty(), "{mode}: {:?}", fx.leftovers());
    }
}

#[test]
fn fetch_redirect_to_http_and_http_errors_fail_with_a_reason() {
    let fx = Fx::new("redirect-http");
    match fx.run(&fx.opts()) {
        Err(ConnectError::DownloadFailed { why }) => assert!(why.contains("HTTPS"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(fx.leftovers().is_empty());

    let fx = Fx::new("http-error");
    match fx.run(&fx.opts()) {
        Err(ConnectError::DownloadFailed { why }) => {
            assert!(why.contains("HTTP error"), "{why}");
            // Nothing curl printed reaches the message.
            assert!(!why.contains("404"), "{why}");
        }
        other => panic!("{other:?}"),
    }
    assert!(fx.leftovers().is_empty());
}

#[test]
fn fetch_without_curl_says_so() {
    let fx = Fx::new("good");
    let mut opts = fx.opts();
    opts.curl = None;
    assert_eq!(fx.run(&opts), Err(ConnectError::NoCurl));
    opts.curl = Some(fx.root.join("nowhere/curl"));
    assert_eq!(fx.run(&opts), Err(ConnectError::NoCurl));
    assert!(fx.leftovers().is_empty());
    assert_eq!(
        fetch::find_curl(Some(fx.root.join("empty").as_os_str())),
        None
    );
}

#[test]
fn fetch_cancel_stops_curl_and_keeps_nothing() {
    let fx = Fx::new("slow");
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let r = fetch::fetch_with(
        &fx.opts(),
        &fx.build,
        &fx.dest(),
        &|got, _| {
            if got > 0 {
                cancel.store(true, Ordering::SeqCst);
            }
        },
        &cancel,
    );
    assert_eq!(r, Err(ConnectError::Cancelled));
    // The fake curl sleeps 30 s after its first bytes.
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    assert!(gone(fx.pid()), "curl still running");
    assert!(fx.leftovers().is_empty(), "{:?}", fx.leftovers());
}

#[test]
fn fetch_cancel_before_start_runs_nothing() {
    let fx = Fx::new("good");
    let cancel = AtomicBool::new(true);
    let r = fetch::fetch_with(&fx.opts(), &fx.build, &fx.dest(), &|_, _| {}, &cancel);
    assert_eq!(r, Err(ConnectError::Cancelled));
    assert!(fx.argv().is_none());
}

#[test]
fn fetch_hung_curl_is_stopped_at_the_time_limit() {
    let fx = Fx::new("hang");
    let mut opts = fx.opts();
    opts.max_time = Duration::from_secs(1);
    let started = Instant::now();
    match fx.run(&opts) {
        Err(ConnectError::DownloadFailed { why }) => assert!(why.contains("timed out"), "{why}"),
        other => panic!("{other:?}"),
    }
    // The fake curl sleeps 30 s; the limit is 1 s plus its 1 s grace.
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    assert!(gone(fx.pid()), "curl still running");
    assert!(fx.leftovers().is_empty());
    assert!(fx.argv().unwrap().contains(&"1".to_string()));
}

#[test]
fn fetch_refuses_a_symlinked_cache_folder() {
    let fx = Fx::new("good");
    let elsewhere = fx.root.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o700)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, fx.cache.join("vr-ide")).unwrap();
    match fx.run(&fx.opts()) {
        Err(ConnectError::DownloadFailed { why }) => assert!(why.contains("cache"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        fs::read_dir(&elsewhere).unwrap().count(),
        0,
        "wrote through"
    );
    assert!(fx.argv().is_none(), "curl ran");
}

#[test]
fn fetch_refuses_a_file_in_place_of_a_cache_folder() {
    let fx = Fx::new("good");
    fs::create_dir_all(fx.cache.join("vr-ide")).unwrap();
    fs::write(fx.cache.join("vr-ide/server"), "x").unwrap();
    assert!(matches!(
        fx.run(&fx.opts()),
        Err(ConnectError::DownloadFailed { .. })
    ));
    assert!(fx.argv().is_none());
}

#[test]
fn fetch_tightens_a_loose_folder_of_ours_to_0700() {
    let fx = Fx::new("good");
    let server = fx.cache.join("vr-ide/server");
    fs::create_dir_all(&server).unwrap();
    fs::set_permissions(fx.cache.join("vr-ide"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&server, fs::Permissions::from_mode(0o777)).unwrap();
    fx.run(&fx.opts()).unwrap();
    assert_eq!(mode_of(&fx.cache.join("vr-ide")), 0o700);
    assert_eq!(mode_of(&server), 0o700);
}

#[test]
fn fetch_refuses_a_cache_base_others_can_write() {
    let fx = Fx::new("good");
    fs::set_permissions(&fx.cache, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(matches!(
        fx.run(&fx.opts()),
        Err(ConnectError::DownloadFailed { .. })
    ));
    assert!(fx.argv().is_none());
}

#[test]
fn fetch_replaces_a_stale_cached_file_with_the_verified_one() {
    let fx = Fx::new("good");
    let dest = fx.dest();
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    fs::write(&dest, b"stale").unwrap();
    fx.run(&fx.opts()).unwrap();
    assert_eq!(fs::read(&dest).unwrap(), fx.bytes);
}

#[test]
fn fetch_refuses_a_plain_http_url_and_an_odd_destination() {
    let fx = Fx::new("good");
    let mut opts = fx.opts();
    opts.url = "http://example.invalid/vr-server".into();
    assert!(matches!(
        fx.run(&opts),
        Err(ConnectError::DownloadFailed { .. })
    ));
    opts.url = "https://example.invalid/a b".into();
    assert!(matches!(
        fx.run(&opts),
        Err(ConnectError::DownloadFailed { .. })
    ));
    assert!(fx.argv().is_none());

    let cancel = AtomicBool::new(false);
    let odd = fx.root.join("cache/somewhere/vr-server");
    assert!(matches!(
        fetch::fetch_with(&fx.opts(), &fx.build, &odd, &|_, _| {}, &cancel),
        Err(ConnectError::DownloadFailed { .. })
    ));
    assert!(fx.argv().is_none());
    assert!(!fx.root.join("cache/somewhere").exists());
}

#[test]
fn fetch_helper_downloads_only_builds_of_the_release_table() {
    // A build that is not in the compiled release table (dev hashes, or none at all) never
    // reaches curl and creates no folder.
    let fx = Fx::new("good");
    let cancel = AtomicBool::new(false);
    let r = fetch::fetch_helper(&fx.build, &fx.dest(), &|_, _| {}, &cancel);
    assert_eq!(r, Err(ConnectError::NoHelperBuild));
    assert!(!fx.cache.join("vr-ide").exists());
}

#[test]
fn fetch_removes_old_leftover_temps_but_not_a_parallel_download() {
    let fx = Fx::new("good");
    let dir = fx.dest().parent().unwrap().to_path_buf();
    fs::create_dir_all(&dir).unwrap();
    let old = dir.join(".vr-server.dl.00000000000000aa");
    let young = dir.join(".vr-server.dl.00000000000000bb");
    fs::write(&old, b"x").unwrap();
    fs::write(&young, b"y").unwrap();
    let hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
    fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(hour_ago)
        .unwrap();
    fx.run(&fx.opts()).unwrap();
    assert!(!old.exists());
    assert!(young.exists());
}

#[test]
fn fetch_refuses_when_the_folder_at_the_cache_path_is_swapped() {
    let fx = Fx::new("swapdir");
    match fx.run(&fx.opts()) {
        Err(ConnectError::DownloadFailed { why }) => assert!(why.contains("cache"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(!fx.dest().exists(), "kept");
    assert!(fx.leftovers().is_empty(), "{:?}", fx.leftovers());
}

#[test]
fn fetch_group_writable_cache_base_names_the_folder_and_the_fix() {
    let fx = Fx::new("good");
    fs::set_permissions(&fx.cache, fs::Permissions::from_mode(0o775)).unwrap();
    match fx.run(&fx.opts()) {
        Err(ConnectError::DownloadFailed { why }) => {
            let dir = fx.cache.display().to_string();
            assert!(why.contains(&dir), "{why}");
            assert!(why.contains(&format!("chmod go-w {dir}")), "{why}");
        }
        other => panic!("{other:?}"),
    }
    assert!(fx.argv().is_none(), "curl ran");
}

#[test]
fn fetch_refuses_a_download_file_with_a_second_link() {
    let fx = Fx::new("hardlink");
    assert_eq!(fx.run(&fx.opts()), Err(ConnectError::DownloadMismatch));
    assert!(!fx.dest().exists(), "kept");
    // Only the extra name the attacker made is left; the download file itself is removed.
    let left = fx.leftovers();
    assert!(left.iter().all(|n| n.ends_with(".link")), "{left:?}");
}
