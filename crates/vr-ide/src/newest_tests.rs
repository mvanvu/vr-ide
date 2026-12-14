//! D-WS2-25: the most recently installed vr-ide runs — the choice by install time (ctime),
//! ties, the running file, missing / non-executable / untrusted candidates, the start's loop
//! guard, the reload target and the one notice of a running vr-ide.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::newest::{self, Stamp, Trust, Watch};

fn st(ino: u64, secs: i64) -> Stamp {
    Stamp {
        dev: 1,
        ino,
        ctime: (secs, 0),
    }
}

fn c(path: &str, ino: u64, secs: i64) -> (PathBuf, Stamp) {
    (PathBuf::from(path), st(ino, secs))
}

const CARGO: &str = "/home/u/.cargo/bin/vr-ide";
const PKG: &str = "/usr/bin/vr-ide";

#[test]
fn the_latest_install_time_wins_and_the_first_wins_a_tie() {
    let cands = [c(CARGO, 1, 100), c(PKG, 2, 200)];
    assert_eq!(newest::pick(&cands).unwrap().0, PathBuf::from(PKG));
    let cands = [c(CARGO, 1, 300), c(PKG, 2, 200)];
    assert_eq!(newest::pick(&cands).unwrap().0, PathBuf::from(CARGO));
    // Same second and nanosecond: the earlier in order (the running binary's path) stays.
    let cands = [c(CARGO, 1, 200), c(PKG, 2, 200)];
    assert_eq!(newest::pick(&cands).unwrap().0, PathBuf::from(CARGO));
    // Nanoseconds count.
    let late = (
        PathBuf::from(PKG),
        Stamp {
            dev: 1,
            ino: 2,
            ctime: (200, 5),
        },
    );
    let cands = [c(CARGO, 1, 200), late];
    assert_eq!(newest::pick(&cands).unwrap().0, PathBuf::from(PKG));
    assert!(newest::pick(&[]).is_none());
}

#[test]
fn only_another_file_installed_strictly_later_replaces_the_running_one() {
    let running = st(1, 200);
    // The running file itself is the latest: stay.
    assert_eq!(
        newest::newer_than(&running, &[c(CARGO, 1, 200), c(PKG, 2, 100)]),
        None
    );
    // Another file with the same install time: stay.
    assert_eq!(newest::newer_than(&running, &[c(PKG, 2, 200)]), None);
    // Older: stay.
    assert_eq!(newest::newer_than(&running, &[c(PKG, 2, 150)]), None);
    // Later: switch.
    assert_eq!(
        newest::newer_than(&running, &[c(CARGO, 1, 200), c(PKG, 2, 250)]),
        Some(PathBuf::from(PKG))
    );
    // An install replaced the running file at the same path (a new inode, later).
    assert_eq!(
        newest::newer_than(&running, &[c(CARGO, 9, 300)]),
        Some(PathBuf::from(CARGO))
    );
    // No candidate at all (all missing or untrusted): stay.
    assert_eq!(newest::newer_than(&running, &[]), None);
}

#[test]
fn the_start_execs_once_and_only_from_an_installed_binary() {
    let cands = [c(CARGO, 1, 100), c(PKG, 2, 200)];
    let run = Some(st(1, 100));
    let pick = |prefer, guard: Option<&str>, loc| {
        newest::start_choice(prefer, guard.map(OsStr::new), 42, loc, run, &cands)
    };
    assert_eq!(pick(true, None, true), Some(PathBuf::from(PKG)));
    // The process the exec started (same pid) never looks again: no loop.
    assert_eq!(pick(true, Some("42"), true), None);
    // A child of it (another pid) that inherited the variable looks as usual.
    assert_eq!(pick(true, Some("7"), true), Some(PathBuf::from(PKG)));
    // Turned off in settings.toml.
    assert_eq!(pick(false, None, true), None);
    // A build in a target folder (cargo run, tests) is never redirected.
    assert_eq!(pick(true, None, false), None);
    // The running file cannot be read: stay.
    assert_eq!(
        newest::start_choice(true, None, 42, true, None, &cands),
        None
    );
}

#[test]
fn the_reload_starts_only_a_strictly_newer_install() {
    let installed = PathBuf::from(CARGO);
    let base = Some(st(1, 100));
    let choose = |base, cands: &[(PathBuf, Stamp)]| {
        newest::reload_choice(true, true, installed.clone(), base, cands)
    };
    // The package was installed after the running path's file: it is started.
    assert_eq!(
        choose(base, &[c(CARGO, 1, 100), c(PKG, 2, 200)]),
        PathBuf::from(PKG)
    );
    // The installed path is the newest: itself.
    assert_eq!(
        choose(Some(st(1, 300)), &[c(CARGO, 1, 300), c(PKG, 2, 200)]),
        installed
    );
    // The installed path is not a candidate (untrusted, or gone for a moment while cargo
    // renames the new file in) and the other install is older: stay, never move back.
    assert_eq!(choose(Some(st(1, 300)), &[c(PKG, 2, 200)]), installed);
    // The same install time: stay.
    assert_eq!(choose(Some(st(1, 200)), &[c(PKG, 2, 200)]), installed);
    // Nothing to compare with: stay.
    assert_eq!(choose(None, &[c(PKG, 2, 200)]), installed);
    // Off, not an install, or nothing trusted: the running binary's path, as before.
    let cands = [c(CARGO, 1, 100), c(PKG, 2, 200)];
    assert_eq!(
        newest::reload_choice(false, true, installed.clone(), base, &cands),
        installed
    );
    assert_eq!(
        newest::reload_choice(true, false, installed.clone(), base, &cands),
        installed
    );
    assert_eq!(choose(base, &[]), installed);
}

#[test]
fn install_locations_follow_cargo_home_and_home() {
    let inst = Path::new(CARGO);
    let l = newest::locations(inst, None, Some(OsStr::new("/home/u")));
    assert_eq!(
        l,
        vec![PathBuf::from(CARGO), PathBuf::from(PKG)],
        "no duplicate"
    );
    let l = newest::locations(
        Path::new(PKG),
        Some(OsStr::new("/opt/cargo")),
        Some(OsStr::new("/home/u")),
    );
    assert_eq!(
        l,
        vec![PathBuf::from(PKG), PathBuf::from("/opt/cargo/bin/vr-ide")]
    );
    // A relative CARGO_HOME or HOME adds nothing of its own.
    let l = newest::locations(
        Path::new(PKG),
        Some(OsStr::new("rel")),
        Some(OsStr::new("also-rel")),
    );
    assert_eq!(l, vec![PathBuf::from(PKG)]);
    let l = newest::locations(
        Path::new(PKG),
        Some(OsStr::new("rel")),
        Some(OsStr::new("/home/u")),
    );
    assert_eq!(l[1], PathBuf::from(CARGO));

    assert!(newest::is_install_location(Path::new(PKG), None, None));
    assert!(newest::is_install_location(
        Path::new(CARGO),
        None,
        Some(OsStr::new("/home/u"))
    ));
    assert!(!newest::is_install_location(
        Path::new("/src/vr-ide/target/debug/vr-ide"),
        None,
        Some(OsStr::new("/home/u"))
    ));
}

fn exe(dir: &Path, name: &str, mode: u32) -> PathBuf {
    let p = dir.join(name);
    fs::write(&p, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(mode)).unwrap();
    p
}

#[test]
fn only_trusted_executable_files_are_candidates() {
    let uid = rustix::process::getuid().as_raw();
    let strict = Trust {
        uid,
        private_gid: None,
    };
    let tmp = crate::tmp_tests::short_dir(".tmp");
    // The temp folder's mode follows the umask (0775 under 0002); every folder above a candidate
    // is checked, so pin it to one only its owner may write.
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let dir = tmp.path().join("bin");
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    let good = exe(&dir, "vr-ide", 0o755);
    let f = newest::trusted(&good, &strict).expect("trusted");
    assert_eq!(f.path, good.canonicalize().unwrap());
    assert_eq!(f.stamp, Stamp::of(&fs::metadata(&good).unwrap()));
    // A symlink counts as the file it names.
    let link = dir.join("link");
    std::os::unix::fs::symlink(&good, &link).unwrap();
    assert_eq!(newest::trusted(&link, &strict).unwrap().path, f.path);
    // Missing, not executable, writable by others, a folder.
    assert!(newest::trusted(&dir.join("missing"), &strict).is_none());
    assert!(newest::trusted(&exe(&dir, "plain", 0o644), &strict).is_none());
    assert!(newest::trusted(&exe(&dir, "ww", 0o757), &strict).is_none());
    assert!(newest::trusted(&dir, &strict).is_none());
    // Owned by neither root nor the user asking.
    if uid != 0 {
        let other = Trust {
            uid: uid + 1,
            private_gid: None,
        };
        assert!(newest::trusted(&good, &other).is_none());
    }
    // Group write (umask 0002): accepted only when the file's group is the user's private
    // group, refused for a shared group.
    let gw = exe(&dir, "gw", 0o775);
    let gid = fs::metadata(&gw).unwrap().gid();
    let private = Trust {
        uid,
        private_gid: Some(gid),
    };
    assert!(newest::trusted(&gw, &private).is_some());
    assert!(newest::trusted(&gw, &strict).is_none(), "a shared group");
    let other_group = Trust {
        uid,
        private_gid: Some(gid.wrapping_add(1)),
    };
    assert!(newest::trusted(&gw, &other_group).is_none());
    // Other write is refused even in the private group.
    assert!(newest::trusted(&exe(&dir, "ow", 0o777), &private).is_none());
    // Any folder above the file counts, not only its own: a folder others may write (without
    // the sticky bit) anywhere up the path is untrusted, whatever the file.
    let open = tmp.path().join("open");
    let deep = open.join("cargo/bin");
    fs::create_dir_all(&deep).unwrap();
    for d in [open.join("cargo"), deep.clone()] {
        fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let inside = exe(&deep, "vr-ide", 0o755);
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(newest::trusted(&inside, &strict).is_none());
    // With the sticky bit (as /tmp) nobody may swap what the user owns: trusted.
    fs::set_permissions(&open, fs::Permissions::from_mode(0o1777)).unwrap();
    assert!(newest::trusted(&inside, &strict).is_some());
    // A group-writable folder above: only for the private group.
    fs::set_permissions(&open, fs::Permissions::from_mode(0o775)).unwrap();
    assert!(newest::trusted(&inside, &strict).is_none());
    assert!(newest::trusted(&inside, &private).is_some());
}

#[test]
fn the_private_group_is_named_like_the_user_and_has_no_one_else() {
    let passwd = "root:x:0:0:root:/root:/bin/bash\nvu:x:1000:1000::/home/vu:/bin/bash\n\
                  ann:x:1001:100::/home/ann:/bin/sh\n";
    let group = "root:x:0:\nusers:x:100:vu,ann\nvu:x:1000:\nshared:x:1002:\n";
    assert!(newest::private_group(group, passwd, 1000, 1000));
    // A group with members, or one named otherwise, is shared.
    assert!(!newest::private_group(group, passwd, 1000, 100));
    assert!(!newest::private_group(group, passwd, 1000, 1002));
    // Listed members make it shared.
    let listed = "vu:x:1000:ann\n";
    assert!(!newest::private_group(listed, passwd, 1000, 1000));
    // Another user whose primary group it is makes it shared.
    let also = format!("{passwd}bob:x:1003:1000::/home/bob:/bin/sh\n");
    assert!(!newest::private_group(group, &also, 1000, 1000));
    // A user or group missing from the files (LDAP), or a gid listed twice: not private.
    assert!(!newest::private_group(group, passwd, 4242, 1000));
    assert!(!newest::private_group("", passwd, 1000, 1000));
    assert!(!newest::private_group(
        "vu:x:1000:\nvu2:x:1000:\n",
        passwd,
        1000,
        1000
    ));
}

#[test]
fn trust_allows_root_or_the_user_and_sticky_folders() {
    let t = Trust {
        uid: 1000,
        private_gid: Some(1000),
    };
    assert!(t.allows(0, 0, 0o755, false));
    assert!(t.allows(1000, 1000, 0o775, false));
    assert!(!t.allows(1000, 100, 0o775, false));
    assert!(!t.allows(1000, 1000, 0o757, false));
    assert!(!t.allows(1001, 1000, 0o755, false));
    assert!(t.allows(0, 0, 0o1777, true));
    assert!(
        !t.allows(0, 0, 0o1777, false),
        "sticky counts for folders only"
    );
    assert!(!t.allows(0, 0, 0o777, true));
}

#[test]
fn a_running_vr_ide_announces_a_newer_install_once() {
    let t0 = Instant::now();
    let found = || Some(PathBuf::from(PKG));
    // Off unless the real start turned it on: the probe never runs.
    let mut w = Watch::default();
    assert_eq!(w.poll(t0, true, || panic!("must not probe")), None);

    let mut w = Watch::default();
    w.enabled = true;
    // Turned off in settings.toml: no probe.
    assert_eq!(w.poll(t0, false, || panic!("must not probe")), None);
    // Nothing newer yet; the next look waits for the interval.
    assert_eq!(w.poll(t0, true, || None), None);
    assert_eq!(
        w.poll(t0 + Duration::from_secs(1), true, || panic!("too early")),
        None
    );
    let later = t0 + newest::WATCH_EVERY;
    assert_eq!(w.poll(later, true, found), Some(PathBuf::from(PKG)));
    // Once per run.
    let much_later = later + newest::WATCH_EVERY * 5;
    assert_eq!(w.poll(much_later, true, || panic!("shown already")), None);
}

#[test]
fn the_notice_names_the_install_in_both_languages() {
    for lang in [vr_config::UiLanguage::En, vr_config::UiLanguage::Vi] {
        let text = crate::i18n::tf(lang, "reload.newer_installed", &[("path", &PKG)]);
        assert!(text.contains(PKG), "{text}");
        assert!(text.contains("/reload"), "{text}");
    }
}
