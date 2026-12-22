//! End to end, install side (R30): the static helper from `dist/server` installed and started on
//! a fake host through `tests/bin/fake-ssh` (no network, no real ssh). Fresh install and reuse,
//! a tampered installed binary, unsafe folders and parents, no checksum tool, parallel connects,
//! a banner and a fake start marker before the real one, noise over the cap, and a reconnect
//! that reaches another install (AC-R3, AC-R4, AC-R21, AC-R22, SEC-R2, SEC-R5, SEC-R16).

mod common;

use std::fs;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::{Host, NoWait, T, mode_of, set_mode, sha};
use vr_core::{Document, motion};
use vr_fs::place::{SaveHow, WorkspaceFs};
use vr_proto::marker::{Nonce, start_marker};
use vr_proto::msg::{ClientMsg, Request};
use vr_remote::builds::{TRIPLES, compiled_builds, manifest_origin};
use vr_remote::error::{ConnectError, Step};
use vr_remote::fs::RemoteFs;
use vr_remote::remote::{FailReason, LinkState, Remote, RemoteEvent};
use vr_remote::ssh::scripts::InstallDir;
use vr_remote::supervisor::Supervisor;

fn ok(r: Result<Remote, ConnectError>) -> Remote {
    r.unwrap_or_else(|e| panic!("connect failed: {e} ({e:?})"))
}

/// The helper answers a real file request: a folder opens and a file reads back.
fn works(h: &Host, remote: &Remote, name: &str) {
    let w = h.home.join(name);
    fs::create_dir_all(&w).expect("mkdir");
    fs::write(w.join("hello.txt"), "hello from the host\n").expect("write");
    let place = RemoteFs::new(remote.clone());
    let root = place.open_root(&w).expect("open root on the real helper");
    let doc = place
        .open_doc(&root.join("hello.txt"), 1 << 20, false)
        .expect("open doc");
    assert_eq!(doc.buffer.text().to_string(), "hello from the host\n");
}

fn shut(h: &Host, remote: Remote) {
    let pid = h.helper_pid();
    remote.shutdown(true);
    assert!(
        common::wait_for(T, || !common::alive(pid)),
        "the helper exits after a shutdown"
    );
}

/// Nothing ran on the host: no launch, no upload, no helper file anywhere under the home.
fn nothing_ran(h: &Host) {
    assert_eq!(h.launches(), 0, "no launch");
    assert_eq!(h.uploads(), 0, "no upload");
    let mut found = Vec::new();
    common::walk(&h.home, &mut |p| {
        let n = p.file_name().map(|n| n.to_string_lossy().into_owned());
        if n.is_some_and(|n| n == "vr-server" || n.starts_with(".vr-server.tmp.")) {
            found.push(p.to_path_buf());
        }
    });
    assert!(found.is_empty(), "no helper or temp file: {found:?}");
    assert!(
        common::procs_under(&h.root)
            .iter()
            .all(|(_, c)| !c.contains("--stdio")),
        "no helper process"
    );
}

/// The `[[build]]` entries of a helper manifest in the layout scripts/build-server.sh writes
/// (dist/server/manifest.toml, server-release.toml), as (triple, sha256, size) sorted by triple.
fn manifest_builds(path: &Path) -> Vec<(String, [u8; 32], u64)> {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut out: Vec<_> = text
        .split("[[build]]")
        .skip(1)
        .map(|entry| {
            let field = |key: &str| {
                entry
                    .lines()
                    .find_map(|l| l.trim().strip_prefix(key)?.trim_start().strip_prefix('='))
                    .map(|v| v.trim().trim_matches('"').to_owned())
                    .unwrap_or_else(|| panic!("{}: a build without {key}", path.display()))
            };
            let hex = field("sha256");
            assert_eq!(hex.len(), 64, "{}: sha256 {hex}", path.display());
            let mut sha256 = [0u8; 32];
            for (i, byte) in sha256.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).expect("hex sha256");
            }
            let size = field("size").parse().expect("size");
            (field("triple"), sha256, size)
        })
        .collect();
    out.sort();
    out
}

#[test]
fn e2e_install_app_carries_the_dist_hashes_and_the_helper_is_static() {
    let Some(b) = need!("e2e_install_app_carries_the_dist_hashes_and_the_helper_is_static") else {
        return;
    };
    // AC-R21: both triples were built, and an app built afterwards carries their sha256.
    for t in TRIPLES {
        let p = common::dist_dir().join(t).join("vr-server");
        assert!(p.is_file(), "{} built", p.display());
    }
    let dist_manifest = || manifest_builds(&common::dist_dir().join("manifest.toml"));
    let dist = match manifest_origin() {
        "dist/server/manifest.toml" => dist_manifest(),
        // D229: master records the release manifest of the current version, and build.rs
        // compiles a dist build that reproduces the released bytes under that origin. It says
        // the same as the dist manifest only when it names exactly these builds.
        "server-release.toml" => {
            let dist = dist_manifest();
            let release =
                manifest_builds(&Path::new(env!("CARGO_MANIFEST_DIR")).join("server-release.toml"));
            assert_eq!(
                release, dist,
                "server-release.toml names the builds of dist/server/manifest.toml"
            );
            dist
        }
        other => {
            // Any other origin was not checked against this build: the case fails like a
            // missing build.
            common::cannot_run(
                "e2e_install_app_carries_the_dist_hashes_and_the_helper_is_static",
                &format!(
                    "compiled table comes from {other}, not dist/server/manifest.toml or a \
                     server-release.toml equal to it"
                ),
            );
            return;
        }
    };
    let mut compiled: Vec<_> = compiled_builds()
        .iter()
        .map(|c| (c.triple.to_owned(), c.sha256, c.size))
        .collect();
    compiled.sort();
    assert_eq!(compiled, dist, "the app carries exactly the dist manifest");
    for (triple, sha256, size) in &dist {
        let bytes = fs::read(common::dist_dir().join(triple).join("vr-server")).expect("read");
        assert_eq!(
            (sha(&bytes), bytes.len() as u64),
            (*sha256, *size),
            "{triple}"
        );
    }
    let c = compiled_builds()
        .iter()
        .find(|c| c.triple == b.triple)
        .expect("local triple compiled in");
    assert_eq!((c.sha256, c.size), (b.sha256, b.size));
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/build-server.sh");
    let out = Command::new("bash")
        .arg(&script)
        .arg("--check-binary")
        .arg(&b.path)
        .output()
        .expect("run build-server.sh");
    assert!(
        out.status.success(),
        "static, stripped ELF: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn e2e_install_fresh_host_uploads_verifies_then_reuses() {
    let Some(b) = need!("e2e_install_fresh_host_uploads_verifies_then_reuses") else {
        return;
    };
    let h = Host::new(&b);
    let (res, steps) = h.connect();
    let remote = ok(res);

    // AC-R3: folders 0700, helper 0500 holding exactly the built bytes, no temp file.
    assert_eq!(mode_of(&h.install_dir()), 0o700);
    assert_eq!(mode_of(&h.version_dir()), 0o700);
    assert_eq!(mode_of(&h.installed()), 0o500);
    assert_eq!(sha(&fs::read(h.installed()).expect("read")), b.sha256);
    assert!(h.temps().is_empty());
    assert_eq!((h.uploads(), h.launches()), (1, 1));
    assert!(steps.contains(&Step::Uploading {
        sent: b.size,
        total: b.size
    }));
    assert_eq!(steps.last(), Some(&Step::Ready));
    // What runs is the installed file, and it is the real helper of this version.
    let pid = h.helper_pid();
    assert_eq!(
        common::cmdline(pid),
        format!("{} --stdio", h.installed().display())
    );
    // The helper made itself not dumpable (SEC-R26): even its own user cannot read its exe link
    // or memory maps, so no other process of the user can read it either.
    let denied = fs::read_link(format!("/proc/{pid}/exe")).expect_err("exe hidden");
    assert_eq!(denied.kind(), std::io::ErrorKind::PermissionDenied);
    // The helper names the account home from the user database, not from $HOME.
    assert!(remote.info().home.is_absolute());
    assert!(remote.info().server.contains(env!("CARGO_PKG_VERSION")));
    works(&h, &remote, "w");
    shut(&h, remote);
    assert!(
        common::wait_for(T, || common::procs_under(&h.root).is_empty()),
        "nothing left after a shutdown: {:?}",
        common::procs_under(&h.root)
    );

    // Same version id with a matching checksum: no upload, one more launch.
    let ino = fs::metadata(h.installed()).expect("meta").ino();
    let (res, steps) = h.connect();
    let remote = ok(res);
    assert_eq!((h.uploads(), h.launches()), (1, 2));
    assert!(!steps.iter().any(|s| matches!(s, Step::Uploading { .. })));
    assert_eq!(fs::metadata(h.installed()).expect("meta").ino(), ino);
    works(&h, &remote, "w2");
    shut(&h, remote);
}

#[test]
fn e2e_install_tampered_binary_is_replaced_and_never_run() {
    let Some(b) = need!("e2e_install_tampered_binary_is_replaced_and_never_run") else {
        return;
    };
    let h = Host::new(&b);
    shut(&h, ok(h.connect().0));
    let ran = h.root.join("ran");
    let evil = format!("#!/bin/sh\ntouch {}\nexit 1\n", ran.display());

    // The installed file replaced by other bytes with the same name and mode. Renamed over it,
    // not written in place: a helper still finishing its exit would make a write fail with
    // ETXTBSY.
    let swap = h.version_dir().join("swap");
    fs::write(&swap, &evil).expect("tamper");
    set_mode(&swap, 0o500);
    fs::rename(&swap, h.installed()).expect("tamper");
    let res = h.connect().0;
    assert!(!ran.exists(), "the altered file never ran");
    let remote = ok(res);
    assert_eq!(sha(&fs::read(h.installed()).expect("read")), b.sha256);
    assert_eq!(h.uploads(), 2, "re-uploaded");
    assert!(h.temps().is_empty());
    works(&h, &remote, "w");
    shut(&h, remote);

    // The installed file swapped for a link to another program.
    let other = h.root.join("other");
    common::write_executable(&other, &evil);
    fs::remove_file(h.installed()).expect("rm");
    symlink(&other, h.installed()).expect("link");
    let res = h.connect().0;
    assert!(!ran.exists(), "the link target never ran");
    let remote = ok(res);
    assert!(!fs::symlink_metadata(h.installed()).unwrap().is_symlink());
    assert_eq!(sha(&fs::read(h.installed()).expect("read")), b.sha256);
    assert_eq!(
        fs::read_to_string(&other).unwrap(),
        evil,
        "target untouched"
    );
    assert_eq!(h.uploads(), 3);
    shut(&h, remote);
}

#[test]
fn e2e_install_unsafe_folders_and_parents_refuse_and_run_nothing() {
    let Some(b) = need!("e2e_install_unsafe_folders_and_parents_refuse_and_run_nothing") else {
        return;
    };
    type Setup = fn(&Host) -> Option<PathBuf>;
    let cases: [(&str, &str, Setup); 7] = [
        ("install dir 0777", "~/.vr-ide-server", |h| {
            fs::create_dir(h.install_dir()).unwrap();
            set_mode(&h.install_dir(), 0o777);
            None
        }),
        ("install dir is a link", "~/.vr-ide-server", |h| {
            let elsewhere = h.home.join("elsewhere");
            fs::create_dir(&elsewhere).unwrap();
            set_mode(&elsewhere, 0o700);
            symlink(&elsewhere, h.install_dir()).unwrap();
            Some(elsewhere)
        }),
        ("version dir is a link", "~/.vr-ide-server", |h| {
            let elsewhere = h.home.join("elsewhere");
            for d in [h.install_dir(), elsewhere.clone()] {
                fs::create_dir(&d).unwrap();
                set_mode(&d, 0o700);
            }
            symlink(&elsewhere, h.version_dir()).unwrap();
            Some(elsewhere)
        }),
        ("version dir group-writable", "~/.vr-ide-server", |h| {
            fs::create_dir(h.install_dir()).unwrap();
            set_mode(&h.install_dir(), 0o700);
            fs::create_dir(h.version_dir()).unwrap();
            set_mode(&h.version_dir(), 0o770);
            None
        }),
        ("home writable by others", "~/.vr-ide-server", |h| {
            set_mode(&h.home, 0o777);
            None
        }),
        ("nested: parent group-writable", "~/a/b", |h| {
            fs::create_dir(h.home.join("a")).unwrap();
            set_mode(&h.home.join("a"), 0o775);
            None
        }),
        ("nested: parent is a link", "~/a/b", |h| {
            let real = h.home.join("real");
            fs::create_dir(&real).unwrap();
            set_mode(&real, 0o700);
            symlink(&real, h.home.join("a")).unwrap();
            Some(real)
        }),
    ];
    for (what, setting, setup) in cases {
        let h = Host::new(&b);
        let target = setup(&h);
        let (res, _) = h.connect_with(&h.options(InstallDir::parse(setting).unwrap()));
        match res {
            Err(ConnectError::BadDir { dir, .. }) => {
                // The message names the configured folder itself, not a prefix of it.
                assert_eq!(dir, setting, "{what}: names the folder")
            }
            Err(e) => panic!("{what}: expected BadDir, got {e:?}"),
            Ok(_) => panic!("{what}: connected"),
        }
        nothing_ran(&h);
        if let Some(t) = target {
            assert_eq!(
                fs::read_dir(&t).unwrap().count(),
                0,
                "{what}: the link target is untouched"
            );
        }
    }
}

#[test]
fn e2e_install_without_a_checksum_tool_refuses_before_upload() {
    let Some(b) = need!("e2e_install_without_a_checksum_tool_refuses_before_upload") else {
        return;
    };
    let h = Host::new(&b);
    // A host PATH with the tools the scripts use, minus every hasher.
    let tools = h.root.join("tools");
    fs::create_dir(&tools).unwrap();
    for t in [
        "sh", "id", "ls", "uname", "mkdir", "cat", "wc", "chmod", "mv", "rm", "find", "dirname",
        "head",
    ] {
        if let Some(src) = ["/usr/bin", "/bin"]
            .iter()
            .map(|d| Path::new(d).join(t))
            .find(|p| p.exists())
        {
            symlink(src, tools.join(t)).unwrap();
        }
    }
    fs::write(h.bin.join("path"), tools.as_os_str().as_encoded_bytes()).unwrap();
    let (res, _) = h.connect();
    assert!(
        matches!(res, Err(ConnectError::NoHasher)),
        "{:?}",
        res.err()
    );
    nothing_ran(&h);
}

#[test]
fn e2e_install_parallel_connects_converge_on_one_binary() {
    let Some(b) = need!("e2e_install_parallel_connects_converge_on_one_binary") else {
        return;
    };
    let h = std::sync::Arc::new(Host::new(&b));
    let threads: Vec<_> = (0..3)
        .map(|_| {
            let h = h.clone();
            std::thread::spawn(move || h.connect().0)
        })
        .collect();
    let remotes: Vec<Remote> = threads
        .into_iter()
        .map(|t| ok(t.join().expect("thread")))
        .collect();
    assert_eq!(sha(&fs::read(h.installed()).expect("read")), b.sha256);
    assert_eq!(mode_of(&h.installed()), 0o500);
    assert!(h.temps().is_empty(), "{:?}", h.temps());
    let names: Vec<_> = fs::read_dir(h.version_dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != "install-id" && n != "log" && !n.starts_with(".lock"))
        .collect();
    assert_eq!(names, ["vr-server"], "one binary, nothing else");
    for (i, r) in remotes.iter().enumerate() {
        works(&h, r, &format!("w{i}"));
    }
    for r in remotes {
        r.shutdown(true);
    }
    assert!(common::wait_for(T, || common::procs_under(&h.root).is_empty()));
}

#[test]
fn e2e_install_banner_and_a_fake_marker_before_the_real_one_are_skipped() {
    let Some(b) = need!("e2e_install_banner_and_a_fake_marker_before_the_real_one_are_skipped")
    else {
        return;
    };
    let h = Host::new(&b);
    // A banner on every remote call, and before the helper: MOTD lines, a start marker with
    // another nonce, a frame that looks real, then a newline.
    h.mode("banner");
    let mut noise = b"Last login: Sun Nov 29 10:00:00 2026\nWelcome!\n".to_vec();
    noise.extend(start_marker(&Nonce::from_bytes(*b"not-the-real-one")));
    ClientMsg::Req {
        stream: 1,
        req: Request::Stat {
            root: 1,
            rel: b"x".to_vec(),
        },
    }
    .encode(&mut noise)
    .unwrap();
    noise.push(b'\n');
    h.noise(&noise);
    let remote = ok(h.connect().0);
    works(&h, &remote, "w");
    shut(&h, remote);
}

#[test]
fn e2e_install_noise_over_the_cap_ends_with_one_error_and_no_helper_left() {
    let Some(b) = need!("e2e_install_noise_over_the_cap_ends_with_one_error_and_no_helper_left")
    else {
        return;
    };
    let h = Host::new(&b);
    h.noise(&b"0123456789abcdef\n".repeat(64 * 1024));
    let started = Instant::now();
    let (res, _) = h.connect();
    let took = started.elapsed();
    assert!(
        matches!(res, Err(ConnectError::StartGarbage { .. })),
        "{:?}",
        res.err()
    );
    assert!(took < Duration::from_secs(10), "bounded: {took:?}");
    assert!(
        common::wait_for(T, || common::procs_under(&h.root).is_empty()),
        "no helper or ssh left: {:?}",
        common::procs_under(&h.root)
    );
}

#[test]
fn e2e_install_reconnect_into_another_install_sends_nothing() {
    let Some(b) = need!("e2e_install_reconnect_into_another_install_sends_nothing") else {
        return;
    };
    let h = Host::new(&b);
    h.helper_env(&[
        "VR_SERVER_LOG=1",
        &format!("VR_SERVER_GRACE_MS={}", common::GRACE_MS),
    ]);
    let w = h.home.join("w");
    fs::create_dir(&w).unwrap();
    fs::write(w.join("a.txt"), "one\n").unwrap();
    let remote = ok(h.connect().0);
    let place = RemoteFs::with_deadline(remote.clone(), Duration::from_secs(5));
    let root = place.open_root(&w).unwrap();
    let mut doc: Document = place.open_doc(&root.join("a.txt"), 1 << 20, false).unwrap();
    let events = remote.events();
    let sup = Supervisor::start(place.clone(), Box::new(h.connector()), Box::new(NoWait));

    // The same target now reaches another account home: another install, another install id.
    let home1 = h.home.clone();
    let home2 = h.root.join("home2");
    fs::create_dir(&home2).unwrap();
    set_mode(&home2, 0o700);
    fs::write(h.bin.join("home"), home2.as_os_str().as_encoded_bytes()).unwrap();
    h.kill_ssh();
    common::until(&events, T, |e| {
        *e == RemoteEvent::StateChanged(LinkState::Stalled)
    });
    // The user's yes to the reconnect.
    sup.retry();

    let got = common::until(&events, T, |e| {
        matches!(e, RemoteEvent::StateChanged(LinkState::Failed(_)))
    });
    assert_eq!(
        *got.last().unwrap(),
        RemoteEvent::StateChanged(LinkState::Failed(FailReason::DifferentServer)),
        "{got:?}"
    );
    sup.stop();
    // The other helper got the handshake and nothing else: no folder, watch or save request.
    let log2 = home2
        .join(".vr-ide-server")
        .join(h.version_dir().file_name().unwrap())
        .join("log");
    assert!(
        common::wait_for(T, || fs::read_to_string(&log2)
            .is_ok_and(|l| l.contains("hello"))),
        "the other helper logged its handshake"
    );
    let text = fs::read_to_string(&log2).unwrap();
    assert!(
        !text.lines().any(|l| l.contains(" req ")),
        "zero requests after the handshake:\n{text}"
    );
    let log1 = h.version_dir().join("log");
    assert!(
        fs::read_to_string(log1).unwrap().contains(" req "),
        "the first helper's log does record requests"
    );
    // A save now answers "not saved" and writes nothing anywhere.
    motion::doc_end(&mut doc.buffer, false);
    doc.buffer.insert_text("two\n");
    assert!(place.save_doc(&mut doc, SaveHow::Checked).is_err());
    assert_eq!(fs::read_to_string(home1.join("w/a.txt")).unwrap(), "one\n");
    assert!(!home2.join("w").exists());
    remote.shutdown(true);
}
