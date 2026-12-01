//! AC-T9: independent session-level checks, all on fake account folders under a
//! throwaway tempdir.

use std::os::unix::fs::symlink;

use super::*;

/// Every entry below `dir` as (path, kind, bytes of a regular file, link target, mtime of the
/// entry itself); never follows a link, never reads a FIFO.
type Entry = (
    PathBuf,
    &'static str,
    Vec<u8>,
    Option<PathBuf>,
    std::time::SystemTime,
);

fn tree(dir: &Path) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let m = std::fs::symlink_metadata(e.path()).unwrap();
            let t = m.modified().unwrap();
            if m.is_dir() {
                todo.push(e.path());
            } else if m.is_symlink() {
                out.push((
                    e.path(),
                    "link",
                    vec![],
                    std::fs::read_link(e.path()).ok(),
                    t,
                ));
            } else if m.is_file() {
                out.push((e.path(), "file", std::fs::read(e.path()).unwrap(), None, t));
            } else {
                out.push((e.path(), "other", vec![], None, t));
            }
        }
    }
    out.sort();
    out
}

/// The account's own two files only (a start also links `projects`, older code).
fn own(dir: &Path) -> Vec<Entry> {
    tree(dir)
        .into_iter()
        .filter(|(p, ..)| p.ends_with(SETTINGS) || p.ends_with(INSTALLED))
        .collect()
}

/// 1 + 2: a named and the default account, different marketplace names; each session turns off
/// only its own account's install, keeps statusLine; both accounts' files are byte- and
/// mtime-identical afterwards.
#[test]
fn two_accounts_two_marketplaces_files_untouched() {
    let mut e = Env::new();
    let work = e.account("work");
    put(&work, INSTALLED, &installed(&["ai-dev-team@fork-x"]));
    put(
        &work,
        SETTINGS,
        &enabled(&[("ai-dev-team@fork-x", true), ("other@y", true)]),
    );
    let mut d = Env::new();
    put(&d.default, INSTALLED, &installed(&["ai-dev-team@mvanvu"]));
    put(
        &d.default,
        SETTINGS,
        &enabled(&[("ai-dev-team@mvanvu", true)]),
    );
    let before = (own(&work), own(&d.default));
    // A later wall-clock second than the files' mtime: a rewrite would show.
    std::thread::park_timeout(Duration::from_millis(1100));
    e.open("claude @work");
    d.open("claude");
    let mut l = e.starts(1);
    l.extend(d.starts(1));
    assert_eq!(l[0].config, work.to_str().unwrap());
    assert_eq!(
        l[0].settings["enabledPlugins"],
        json!({"ai-dev-team@fork-x": false})
    );
    assert_eq!(
        l[1].settings["enabledPlugins"],
        json!({"ai-dev-team@mvanvu": false})
    );
    for s in &l {
        assert!(s.argv.contains("--plugin-dir"), "{}", s.argv);
        assert!(s.settings["statusLine"]["command"].is_string());
    }
    assert!(e.plugin_notices().is_empty() && d.plugin_notices().is_empty());
    assert_eq!((own(&work), own(&d.default)), before);
    println!(
        "ARGV0 {}\nSET0 {}\nARGV1 {}\nSET1 {}",
        l[0].argv, l[0].settings, l[1].argv, l[1].settings
    );
}

/// 3: hostile files in the named account, in both file names. No crash, no stall, the session
/// starts with `--plugin-dir`, exactly one notice naming the account and the uninstall command
/// (except a symlink to a good file or a dangling one), nothing in the account changed.
#[test]
fn hostile_files_never_stop_the_start() {
    type Make = Box<dyn Fn(&Path, &Path)>;
    let outside = tempfile::tempdir().unwrap();
    let good = outside.path().join("good.json");
    std::fs::write(&good, installed(&["ai-dev-team@linked"])).unwrap();
    fifo(&outside.path().join("pipe"));
    let lead = |d: &Path| std::fs::create_dir_all(d.join("plugins")).unwrap();
    let cases: Vec<(&str, Make, bool)> = vec![
        (
            "malformed installed",
            Box::new(|d, _| put(d, INSTALLED, "{\"plugins\": {")),
            true,
        ),
        (
            "malformed settings",
            Box::new(|d, _| put(d, SETTINGS, "}{")),
            true,
        ),
        (
            "huge sparse 300MB installed",
            Box::new(move |d, _| {
                lead(d);
                std::fs::File::create(d.join(INSTALLED))
                    .unwrap()
                    .set_len(300 << 20)
                    .unwrap();
            }),
            true,
        ),
        (
            "huge settings 2MB",
            Box::new(|d, _| {
                put(
                    d,
                    SETTINGS,
                    &format!("{{\"a\":\"{}\"}}", "x".repeat(2 << 20)),
                )
            }),
            true,
        ),
        (
            "fifo installed",
            Box::new(|d, _| fifo(&d.join(INSTALLED))),
            true,
        ),
        (
            "fifo settings",
            Box::new(|d, _| fifo(&d.join(SETTINGS))),
            true,
        ),
        (
            "symlink to a fifo",
            Box::new(move |d, o| {
                lead(d);
                symlink(o.join("pipe"), d.join(INSTALLED)).unwrap();
            }),
            true,
        ),
        (
            "symlink to /dev/zero",
            Box::new(move |d, _| {
                lead(d);
                symlink("/dev/zero", d.join(INSTALLED)).unwrap();
            }),
            true,
        ),
        (
            "symlink loop",
            Box::new(move |d, _| {
                lead(d);
                symlink(d.join(INSTALLED), d.join(INSTALLED)).unwrap();
            }),
            true,
        ),
        (
            "settings symlink to a folder",
            Box::new(|d, o| symlink(o, d.join(SETTINGS)).unwrap()),
            true,
        ),
        (
            "symlink to a good file",
            Box::new(move |d, o| {
                lead(d);
                symlink(o.join("good.json"), d.join(INSTALLED)).unwrap();
            }),
            false,
        ),
        (
            "dangling symlink",
            Box::new(move |d, _| {
                lead(d);
                symlink(d.join("nowhere"), d.join(INSTALLED)).unwrap();
            }),
            false,
        ),
    ];
    for (name, make, notice_expected) in cases {
        let mut e = Env::new();
        let work = e.account("work");
        make(&work, outside.path());
        let keep = |v: Vec<Entry>| -> Vec<Entry> {
            v.into_iter()
                .filter(|(p, ..)| !p.ends_with("projects"))
                .collect()
        };
        let before = keep(tree(&work));
        let t = Instant::now();
        e.open("claude @work");
        let l = e.starts(1);
        assert!(
            t.elapsed() < Duration::from_secs(30),
            "{name}: slow {:?}",
            t.elapsed()
        );
        assert!(l[0].argv.contains("--plugin-dir"), "{name}: {}", l[0].argv);
        assert_eq!(l[0].config, work.to_str().unwrap(), "{name}");
        let n = e.plugin_notices();
        if notice_expected {
            assert_eq!(n.len(), 1, "{name}: {n:?}");
            assert!(n[0].contains("claude account work"), "{name}: {n:?}");
            assert!(
                n[0].ends_with(&format!(
                    "To remove the installed one: CLAUDE_CONFIG_DIR='{}' claude plugin uninstall \
                     ai-dev-team",
                    work.display()
                )),
                "{name}: {n:?}"
            );
        } else {
            assert!(n.is_empty(), "{name}: {n:?}");
        }
        assert_eq!(keep(tree(&work)), before, "{name}: account folder changed");
        println!(
            "CASE {name}: ok notices={} enabledPlugins={}",
            n.len(),
            l[0].settings.get("enabledPlugins").unwrap_or(&Value::Null)
        );
        if let Some(n) = n.first() {
            println!("NOTICE {name}: {n}");
        }
    }
}

/// 4: the first account is switched away from; the second's start lists only the second's.
#[test]
fn switch_lists_only_the_new_accounts_install() {
    let mut e = Env::new();
    let a = e.account("a");
    put(&a, INSTALLED, &installed(&["ai-dev-team@a-market"]));
    let b = e.account("b");
    put(&b, SETTINGS, &enabled(&[("ai-dev-team@b-market", true)]));
    e.open("claude @a");
    e.starts(1);
    crate::ai::switch::to_account(&mut e.app, 0, Some("b".into()), Instant::now()).unwrap();
    let deadline = Instant::now() + CHECK_WAIT;
    while e.app.ai.sessions[0].account.as_deref() != Some("b") {
        assert!(Instant::now() < deadline, "never switched");
        e.settle();
        std::thread::park_timeout(Duration::from_millis(10));
    }
    let l = e.starts(2);
    assert_eq!(
        l[0].settings["enabledPlugins"],
        json!({"ai-dev-team@a-market": false})
    );
    assert_eq!(
        l[1].settings["enabledPlugins"],
        json!({"ai-dev-team@b-market": false})
    );
    assert!(!l[1].settings.to_string().contains("a-market"));
    assert_eq!(l[1].config, b.to_str().unwrap());
    println!("SET0 {}\nSET1 {}", l[0].settings, l[1].settings);
}

/// 6: workers: no account scan and no `enabledPlugins` anywhere in the orchestrator's production
/// code, the worker settings carry none, and the argv builders keep `--setting-sources=`.
#[test]
fn workers_have_no_account_scan_and_keep_setting_sources() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/orch");
    let mut seen = 0;
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "rs") {
            let text = std::fs::read_to_string(&p).unwrap();
            let prod = text.split("#[cfg(test)]").next().unwrap();
            for bad in ["plugin_installs", "enabledPlugins", "installed_plugins"] {
                assert!(!prod.contains(bad), "{} mentions {bad}", p.display());
            }
            seen += 1;
        }
    }
    assert!(seen > 20);
    let w = std::fs::read_to_string(dir.join("worker.rs")).unwrap();
    let prod = w.split("#[cfg(test)]").next().unwrap();
    assert_eq!(prod.matches("\"--setting-sources=\"").count(), 2);
    for agent in [
        crate::orch::mcp::Agent::Developer,
        crate::orch::mcp::Agent::Reviewer,
        crate::orch::mcp::Agent::Qc,
    ] {
        let v = crate::orch::worker::settings_json(&[], agent);
        assert!(v.get("enabledPlugins").is_none(), "{v}");
    }
}
